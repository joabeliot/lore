// LOR-9 / LOR-10: profiles at init, migrating a legacy lore, and `lore context`.

mod common;

use common::{stdout, text, Sandbox};

fn create(sb: &Sandbox, extra: &[&str]) -> std::process::Output {
    let repo = sb.repo();
    let mut args = vec![
        "create",
        "project",
        "--name",
        "demo",
        "--description",
        "d",
        "--wrk-dir",
        repo.to_str().unwrap(),
        "--shorthand",
        "P",
    ];
    args.extend_from_slice(extra);
    sb.run(&args)
}

#[test]
fn a_frontend_project_gets_tier_one_stubs_and_nothing_empty() {
    let sb = Sandbox::new();
    let out = create(&sb, &["--profile", "frontend"]);
    assert!(out.status.success(), "{}", text(&out));
    for f in [
        "INDEX.md",
        "GUARDRAILS.md",
        "STATE.md",
        "testing/registry.md",
        "references.md",
        "local/README.md",
    ] {
        assert!(sb.lore_dir().join(f).exists(), "{f} missing");
    }
    let month = chrono::Local::now().format("%Y-%m").to_string();
    assert!(sb.read(&format!("lore/log/{month}.md")).contains("frontend profile"));
    let index = sb.read("lore/INDEX.md");
    assert!(
        index.contains("architecture/navigation.md") && index.contains("design/system.md"),
        "frontend rows listed"
    );
    assert!(!index.contains("ops/incidents"), "no backend rows in a frontend index");
    assert!(
        !sb.lore_dir().join("design").exists(),
        "profile folders aren't created empty"
    );
    assert!(!sb.lore_dir().join("CONTEXT.md").exists());
    assert!(sb.read("lore/config.yml").contains("profile: frontend"));
    assert!(sb.read(".gitignore").contains("lore/local/"));
}

#[test]
fn backend_rows_and_a_bad_profile() {
    let sb = Sandbox::new();
    assert!(create(&sb, &["--profile", "backend"]).status.success());
    assert!(sb.read("lore/INDEX.md").contains("contracts/consumers/<client>.md"));
    let other = Sandbox::new();
    let bad = create(&other, &["--profile", "mobile"]);
    assert!(!bad.status.success());
    assert!(text(&bad).contains("backend or frontend"));
    assert!(
        !other.lore_dir().join("config.yml").exists(),
        "nothing written for a bad profile"
    );
}

#[test]
fn gitignore_is_appended_once_and_existing_files_are_kept() {
    let sb = Sandbox::new();
    sb.write(".gitignore", "target/");
    sb.write("lore/GUARDRAILS.md", "# mine\n");
    assert!(create(&sb, &["--profile", "backend"]).status.success());
    let gi = sb.read(".gitignore");
    assert!(gi.starts_with("target/\n"), "{gi}");
    assert_eq!(gi.matches("lore/local/").count(), 1);
    assert_eq!(
        sb.read("lore/GUARDRAILS.md"),
        "# mine\n",
        "an existing file is never overwritten"
    );
    // edit project keeps the profile in config.yml.
    sb.lore(&["edit", "project", "--description", "new"]);
    assert!(sb.read("lore/config.yml").contains("profile: backend"));
}

#[test]
fn no_profile_keeps_the_legacy_layout() {
    let sb = Sandbox::new();
    assert!(create(&sb, &[]).status.success());
    assert!(!sb.lore_dir().join("STATE.md").exists());
    assert!(!sb.read("lore/config.yml").contains("profile"));
}

const LEGACY_CONTEXT: &str =
    "# Context\n\n**Focus:** shipping\n**Phase:** Beta\n**Open:** a, b\n**Next:** c\n\n---\n\n## Log\n\n\
### 2026-10-09 — JB\nOctober work.\nLoaded: x\n\n---\n\n\
### 2026-09-30 — JB\nSeptember work.\n\n---\n\n\
### 2026-10-01 (cont.) — JB / agy\nMore October.\n";

fn legacy(sb: &Sandbox) {
    sb.create_project("L");
    sb.write("lore/CONTEXT.md", LEGACY_CONTEXT);
    sb.write("lore/architecture/models.md", "# Models\nUser { id }\n");
    sb.write("lore/architecture/apis.md", "# APIs\nGET /users\n");
}

#[test]
fn migrate_splits_context_and_moves_backend_files_without_deleting() {
    let sb = Sandbox::new();
    legacy(&sb);
    let out = sb.lore(&["migrate", "--profile", "backend"]);
    assert!(stdout(&out).contains("Nothing was deleted"));

    assert_eq!(
        sb.read("lore/STATE.md"),
        "# State\n\n**Focus:** shipping\n**Phase:** Beta\n**Open:** a, b\n**Next:** c\n"
    );
    let sept = sb.read("lore/log/2026-09.md");
    let oct = sb.read("lore/log/2026-10.md");
    assert!(sept.contains("### 2026-09-30 — JB\nSeptember work.\n"), "{sept}");
    assert!(oct.contains("### 2026-10-09 — JB\nOctober work.\nLoaded: x\n"), "{oct}");
    assert!(
        oct.find("2026-10-09").unwrap() < oct.find("2026-10-01").unwrap(),
        "original order kept"
    );
    assert_eq!(sb.read("lore/architecture/data/models.md"), "# Models\nUser { id }\n");
    assert_eq!(sb.read("lore/apis/main.md"), "# APIs\nGET /users\n");
    assert!(sb.lore_dir().join("CONTEXT.md").exists() && sb.lore_dir().join("architecture/models.md").exists());
    assert!(sb.read("lore/config.yml").contains("profile: backend"));

    // Idempotent: a second run copies nothing twice.
    sb.lore(&["migrate"]);
    assert_eq!(sb.read("lore/log/2026-10.md"), oct);
}

#[test]
fn migrate_dry_run_writes_nothing() {
    let sb = Sandbox::new();
    legacy(&sb);
    let out = sb.lore(&["migrate", "--profile", "backend", "--dry-run"]);
    assert!(stdout(&out).contains("Dry run"));
    assert!(!sb.lore_dir().join("STATE.md").exists());
    assert!(!sb.lore_dir().join("log").exists());
}

#[test]
fn frontend_migration_leaves_architecture_files_for_a_person() {
    let sb = Sandbox::new();
    legacy(&sb);
    let out = sb.lore(&["migrate", "--profile", "frontend"]);
    assert!(stdout(&out).contains("judgment call"), "{}", stdout(&out));
    assert!(!sb.lore_dir().join("architecture/data").exists());
    assert!(sb.lore_dir().join("STATE.md").exists());
}

#[test]
fn finish_needs_the_name_and_only_removes_what_was_copied() {
    let sb = Sandbox::new();
    legacy(&sb);
    sb.lore(&["migrate", "--profile", "backend"]);
    sb.lore_fails(&["migrate", "--finish"]);
    assert!(sb.lore_dir().join("CONTEXT.md").exists());
    // An edit after migrating means the copy no longer matches: kept.
    sb.write("lore/architecture/apis.md", "# APIs\nGET /users\nPOST /users\n");
    let out = sb.lore(&["migrate", "--finish", "--confirm", "demo"]);
    assert!(!sb.lore_dir().join("CONTEXT.md").exists());
    assert!(!sb.lore_dir().join("architecture/models.md").exists());
    assert!(sb.lore_dir().join("architecture/apis.md").exists(), "{}", stdout(&out));
    assert!(stdout(&out).contains("differs"));
}

#[test]
fn context_prints_tier_one_for_a_profile_project() {
    let sb = Sandbox::new();
    assert!(create(&sb, &["--profile", "backend"]).status.success());
    sb.write("lore/local/accounts.md", "use the work gh account here\n");
    sb.write("lore/OG.md", "private journal\n");
    sb.write("lore/sessions/raw.md", "raw capture\n");
    // Dated after anything `create project` logs today, whenever today is
    // (this test went red once the calendar passed 2026-10).
    let mut log = String::from("# Log — 2999-10\n");
    for d in 1..=8 {
        log.push_str(&format!("\n### 2999-10-0{d} — dev\nentry {d}\n"));
    }
    sb.write("lore/log/2999-10.md", &log);
    let sub = sb.repo().join("src/deep");
    std::fs::create_dir_all(&sub).unwrap();
    let out = stdout(&sb.run_in(&sub, &["context", "--entries", "3"]));
    for want in [
        "lore/INDEX.md",
        "lore/GUARDRAILS.md",
        "lore/STATE.md",
        "entry 6",
        "entry 8",
        "use the work gh account",
    ] {
        assert!(out.contains(want), "missing {want}:\n{out}");
    }
    assert!(!out.contains("entry 5"), "only the latest 3");
    assert!(
        !out.contains("private journal") && !out.contains("raw capture"),
        "never OG.md or sessions/"
    );
}

#[test]
fn context_on_a_legacy_project_keeps_the_header_however_long_the_log() {
    // The old hook was `tail -150 CONTEXT.md`: past 150 lines the header vanished.
    let sb = Sandbox::new();
    sb.create_project("L");
    let mut ctx = String::from("# Context\n\n**Focus:** the header that used to get cut\n**Next:** x\n\n## Log\n");
    for i in 0..120 {
        ctx.push_str(&format!(
            "\n### 2026-09-{:02} — dev\nline a {i}\nline b\nline c\n",
            (i % 28) + 1
        ));
    }
    sb.write("lore/CONTEXT.md", &ctx);
    let out = stdout(&sb.lore(&["context"]));
    assert!(out.contains("the header that used to get cut"), "{out}");
    assert_eq!(out.matches("### 2026-09-").count(), 5, "default 5 entries");
}

#[test]
fn context_outside_a_project_is_silent_and_succeeds() {
    let sb = Sandbox::new();
    let out = sb.run_in(&sb.root, &["context"]);
    assert!(out.status.success());
    assert!(stdout(&out).is_empty());
}

#[test]
fn context_for_a_file_loads_the_lore_that_covers_it() {
    let sb = Sandbox::new();
    assert!(create(&sb, &["--profile", "frontend"]).status.success());
    sb.write(
        "lore/features/home/stewardship.md",
        "---\npaths: [lib/home/stewardship/**]\nverified_at: abc\n---\n# Stewardship flow\n",
    );
    sb.write(
        "lore/features/auth/login.md",
        "---\npaths: [lib/auth/**]\n---\n# Login\n",
    );
    sb.write("lib/home/stewardship/card.dart", "");
    let out = stdout(&sb.lore(&["context", "--for", "lib/home/stewardship/card.dart"]));
    assert!(out.contains("# Stewardship flow"), "{out}");
    assert!(!out.contains("# Login"));
}

#[test]
fn a_closed_pipe_is_not_a_panic() {
    let sb = Sandbox::new();
    assert!(create(&sb, &["--profile", "backend"]).status.success());
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("'{}' context | head -n 1", env!("CARGO_BIN_EXE_lore")))
        .env("HOME", sb.home())
        .current_dir(sb.repo())
        .output()
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("panicked"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
