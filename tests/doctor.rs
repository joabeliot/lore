// LOR-14/15/16/17: `lore doctor`, `lore log archive`, and the write-back
// warning on `ticket done`.

mod common;

use common::{stdout, text, Sandbox};

fn backend() -> Sandbox {
    let sb = Sandbox::new();
    let repo = sb.repo();
    let out = sb.run(&[
        "create",
        "project",
        "--name",
        "demo",
        "--description",
        "d",
        "--wrk-dir",
        repo.to_str().unwrap(),
        "--shorthand",
        "D",
        "--profile",
        "backend",
    ]);
    assert!(out.status.success(), "{}", text(&out));
    sb
}

fn doctor(sb: &Sandbox, args: &[&str]) -> String {
    let mut a = vec!["doctor"];
    a.extend_from_slice(args);
    stdout(&sb.lore(&a))
}

#[test]
fn docs_that_name_missing_files_commands_or_routes_are_flagged() {
    let sb = backend();
    sb.write("src/server/routes.ts", "app.get('/api/users', h)\n");
    sb.write("src/main.rs", "fn main() {}\n");
    sb.write(
        "lore/architecture/overview.md",
        "# Overview\nEntry: `src/main.rs`, also just `main.rs`. Old: `src/old_server.rs`.\n\
         Lore files: `testing/registry.md`, gone: `features/payments.md`.\n\
         Run `lore ticket done D-1` (fine) or `lore ticket finish D-1` (no such command).\n\
         Routes: `/api/users` is real, `/api/orders` is not.\n\
         Placeholders are skipped: `features/<area>/<flow>.md`, `log/YYYY-MM.md`, `tests/**`.\n\
         ```\n`src/in_a_fence.rs`\n```\n",
    );
    let out = doctor(&sb, &["docs"]);
    for want in [
        "`src/old_server.rs` doesn't exist",
        "`features/payments.md` doesn't exist",
        "`lore ticket finish` isn't a lore command",
        "route `/api/orders`",
    ] {
        assert!(out.contains(want), "missing {want}:\n{out}");
    }
    for not in [
        "src/main.rs",
        "`main.rs`",
        "testing/registry.md",
        "D-1` isn't",
        "/api/users",
        "<area>",
        "YYYY",
        "in_a_fence",
    ] {
        assert!(
            !out.contains(&format!("{not}` doesn't")) && !out.contains(&format!("`{not}")),
            "false positive {not}:\n{out}"
        );
    }
    assert!(out.contains("overview.md:2"), "points at the line: {out}");
}

#[test]
fn ideas_and_the_log_are_history_not_drift() {
    let sb = backend();
    sb.write(
        "lore/ideas/other-repo.md",
        "`worker/src/index.js` lives in another repo\n",
    );
    sb.write(
        "lore/log/2026-01.md",
        "# Log\n\n### 2026-01-01 — x\nremoved `src/gone.rs`\n",
    );
    assert!(doctor(&sb, &["docs"]).contains("nothing found"));
    assert!(doctor(&sb, &["docs", "--all"]).contains("worker/src/index.js"));
    assert!(
        !doctor(&sb, &["docs", "--all"]).contains("gone.rs"),
        "the log is never checked"
    );
}

#[test]
fn strict_and_json() {
    let sb = backend();
    sb.write("lore/architecture/overview.md", "`nope.rs`\n");
    let out = sb.lore_fails(&["doctor", "docs", "--strict"]);
    assert!(text(&out).contains("1 finding"));
    let json: serde_json::Value = serde_json::from_str(&doctor(&sb, &["docs", "--json"])).unwrap();
    assert_eq!(json[0]["area"], "docs");
    assert_eq!(json[0]["at"], "lore/architecture/overview.md:1");
}

/// A ticket file with one in-progress ticket whose last activity was `days` ago.
fn quiet_ticket(sb: &Sandbox, days: i64) {
    let when = (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
    let t = serde_json::json!({
        "shorthand": "D", "counter": 2,
        "tickets": [{"id": "D-1", "name": "quiet", "status": "inprogress", "priority": "P1", "assigned_to": "agy",
                     "logs": [{"at": when, "event": "started", "detail": "agy"}]}]
    });
    std::fs::write(sb.ticket_json(), t.to_string()).unwrap();
}

#[test]
fn quiet_tickets_are_stale() {
    let sb = backend();
    quiet_ticket(&sb, 9);
    let out = doctor(&sb, &["tickets"]);
    assert!(
        out.contains("D-1") && out.contains("no activity for 9 days") && out.contains("agy"),
        "{out}"
    );
    assert!(doctor(&sb, &["tickets", "--stale-days", "30"]).contains("nothing found"));
    quiet_ticket(&sb, 0);
    assert!(doctor(&sb, &["tickets"]).contains("nothing found"));
}

#[test]
fn a_ticket_that_passes_the_gate_but_is_open_is_flagged() {
    let sb = backend();
    sb.lore(&["ticket", "add", "--name", "finished", "--verify", "ok: true"]);
    sb.git_init();
    sb.lore(&["ticket", "start", "D-1", "--agent", "agy"]);
    sb.lore(&["inspect", "D-1"]);
    sb.lore(&["ticket", "review", "D-1", "--reviewer", "codex", "--approve"]);
    let out = doctor(&sb, &["tickets"]);
    assert!(out.contains("passes the done gate but is still review"), "{out}");
}

#[test]
fn state_older_than_the_log_is_flagged() {
    let sb = backend();
    sb.git_init(); // STATE.md committed today
    let tomorrow = (chrono::Local::now() + chrono::Duration::days(1))
        .format("%Y-%m-%d")
        .to_string();
    let month = &tomorrow[..7];
    let path = format!("lore/log/{month}.md");
    let mut log = std::fs::read_to_string(sb.repo().join(&path)).unwrap_or_else(|_| format!("# Log — {month}\n"));
    log.push_str(&format!("\n### {tomorrow} — dev\nlater work\n"));
    sb.write(&path, &log);
    let out = doctor(&sb, &["state"]);
    assert!(out.contains("rewrite Focus/Phase/Open/Next"), "{out}");
}

#[test]
fn a_legacy_lore_is_pointed_at_migrate() {
    let sb = Sandbox::new();
    sb.create_project("L");
    sb.write("lore/CONTEXT.md", "# Context\n**Focus:** x\n");
    assert!(doctor(&sb, &["state"]).contains("lore migrate"));
}

#[test]
fn log_archive_keeps_the_latest_months() {
    let sb = backend();
    for m in ["2026-01", "2026-02", "2026-03", "2026-04", "2026-05"] {
        sb.write(&format!("lore/log/{m}.md"), &format!("# Log — {m}\n"));
    }
    assert!(doctor(&sb, &["state"]).contains("lore log archive"));
    sb.lore(&["log", "archive", "--keep", "3"]);
    let mut left: Vec<String> = std::fs::read_dir(sb.lore_dir().join("log"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".md"))
        .collect();
    left.sort();
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(sb.lore_dir().join("log/archive/2026-01.md").exists());
    // `lore context` still reads the current months.
    sb.lore(&["context"]);
}

#[test]
fn done_warns_about_lore_that_was_not_written_back() {
    let sb = backend();
    sb.lore(&["ticket", "add", "--name", "x", "--context", "features/flow.md"]);
    sb.git_init();
    sb.lore(&["ticket", "start", "D-1", "--agent", "agy"]);
    sb.write("src/code.rs", "// work\n");
    sb.git(&["add", "-A"]);
    sb.git(&["commit", "-qm", "work"]);
    let out = sb.lore(&["ticket", "done", "D-1", "--force", "--reason", "test"]);
    let t = text(&out);
    for want in ["STATE.md", "a log/ entry", "testing/registry.md", "features/flow.md"] {
        assert!(t.contains(want), "missing {want}: {t}");
    }

    // Written back: no warning.
    sb.lore(&["ticket", "add", "--name", "y"]);
    sb.lore(&["ticket", "start", "D-2", "--agent", "agy"]);
    sb.write("src/code.rs", "// more\n");
    sb.write("lore/STATE.md", "# State\n**Focus:** y\n");
    let month = chrono::Local::now().format("%Y-%m").to_string();
    sb.write(
        &format!("lore/log/{month}.md"),
        "# Log\n\n### 2026-10-17 — dev\ny done\n",
    );
    sb.write("lore/testing/registry.md", "# Test Registry\nmore\n");
    let out = sb.lore(&["ticket", "done", "D-2", "--force", "--reason", "test"]);
    assert!(!text(&out).contains("weren't updated"), "{}", text(&out));
}
