// LOR-7 audit remainders: the installer's hooks, `lore doctor linked`,
// nested lores in `lore context`, and `lore update` telling the truth.

mod common;

use common::{stdout, text, Sandbox};
use std::process::Command;

fn install(sb: &Sandbox, args: &[&str]) -> std::process::Output {
    // The freshly built binary is "the installed lore" for --verify.
    let bin_dir = std::path::Path::new(env!("CARGO_BIN_EXE_lore")).parent().unwrap();
    Command::new("bash")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/install.sh"))
        .args(args)
        .env("HOME", sb.home())
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin", bin_dir.display()),
        )
        .output()
        .unwrap()
}

fn settings(sb: &Sandbox) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(sb.home().join(".claude/settings.json")).unwrap()).unwrap()
}

fn backups(sb: &Sandbox) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(sb.home().join(".claude"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().contains(".lore-backup-"))
        .collect()
}

/// The lore commands wired to `event`.
fn lore_hooks(v: &serde_json::Value, event: &str) -> Vec<String> {
    v["hooks"][event]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .flat_map(|e| e["hooks"].as_array().cloned().unwrap_or_default())
                .filter_map(|h| h["command"].as_str().map(str::to_string))
                .filter(|c| c.contains("lore hook "))
                .collect()
        })
        .unwrap_or_default()
}

const OLD_HOOK: &str = "if [ -d \"lore\" ]; then echo \"=== Project lore auto-loaded by global hook ===\"; echo \"\"; echo \"--- lore/GUARDRAILS.md ---\"; cat lore/GUARDRAILS.md 2>/dev/null; echo \"\"; echo \"--- lore/CONTEXT.md (last 150 lines) ---\"; tail -150 lore/CONTEXT.md 2>/dev/null; fi";

const EVENTS: [(&str, &str); 6] = [
    ("SessionStart", "session-start"),
    ("UserPromptSubmit", "user-prompt"),
    ("PostToolUse", "post-tool"),
    ("PostToolUseFailure", "post-tool-failure"),
    ("Stop", "stop"),
    ("SessionEnd", "session-end"),
];

#[test]
fn the_installer_wires_every_session_log_hook_once() {
    let sb = Sandbox::new();
    std::fs::create_dir_all(sb.home().join(".claude")).unwrap();
    let out = install(&sb, &["--claude"]);
    assert!(out.status.success(), "{}", text(&out));
    let v = settings(&sb);
    for (event, name) in EVENTS {
        let cmds = lore_hooks(&v, event);
        assert_eq!(cmds.len(), 1, "{event}: {cmds:?}");
        assert!(cmds[0].contains(&format!("lore hook {name}")), "{event}: {cmds:?}");
        assert!(
            cmds[0].ends_with("|| true"),
            "a hook never fails a session: {}",
            cmds[0]
        );
    }
    assert!(
        text(&out).contains("✓ SessionStart") && text(&out).contains("✓ Stop"),
        "{}",
        text(&out)
    );
    assert!(backups(&sb).is_empty(), "nothing existed to back up");
    assert!(sb.home().join(".claude/skills/lore/SKILL.md").exists());

    // Twice is a no-op: same file, no backup.
    let first = std::fs::read_to_string(sb.home().join(".claude/settings.json")).unwrap();
    let out = install(&sb, &["--claude"]);
    assert!(text(&out).contains("already installed"), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(sb.home().join(".claude/settings.json")).unwrap(),
        first
    );
    assert!(backups(&sb).is_empty());
    assert!(install(&sb, &["--verify"]).status.success());
}

#[test]
fn the_installer_keeps_other_hooks_and_settings_and_backs_up_first() {
    let sb = Sandbox::new();
    std::fs::create_dir_all(sb.home().join(".claude")).unwrap();
    let mine = serde_json::json!({
        "model": "fable",
        "permissions": {"allow": ["Bash(ls:*)"]},
        "hooks": {
            "PostToolUse": [{"matcher": "Edit|Write", "hooks": [{"type": "command", "command": "prettier --write", "timeout": 30}]}],
            "Notification": [{"hooks": [{"type": "command", "command": "say done"}]}],
            "Stop": [{"hooks": [{"type": "command", "command": "afplay ding.aiff"}]}]
        }
    });
    let original = serde_json::to_string_pretty(&mine).unwrap();
    std::fs::write(sb.home().join(".claude/settings.json"), &original).unwrap();
    let out = install(&sb, &["--claude"]);
    assert!(out.status.success(), "{}", text(&out));
    let v = settings(&sb);
    assert_eq!(v["model"], "fable");
    assert_eq!(v["permissions"], mine["permissions"]);
    assert_eq!(v["hooks"]["Notification"], mine["hooks"]["Notification"]);
    assert_eq!(
        v["hooks"]["PostToolUse"][0], mine["hooks"]["PostToolUse"][0],
        "their hook is first and unchanged"
    );
    assert_eq!(v["hooks"]["Stop"][0], mine["hooks"]["Stop"][0]);
    for (event, _) in EVENTS {
        assert_eq!(lore_hooks(&v, event).len(), 1, "{event}");
    }
    let b = backups(&sb);
    assert_eq!(b.len(), 1, "{b:?}");
    assert_eq!(
        std::fs::read_to_string(&b[0]).unwrap(),
        original,
        "the backup is the file as it was"
    );
}

#[test]
fn the_installer_swaps_old_lore_session_start_hooks_stock_or_customised() {
    // LOR-10: the stock `tail -150 CONTEXT.md` hook, a customised copy of it
    // (this is what JB's machine has), and the 0.1 `lore context` hook.
    let custom = format!("case \"$PWD\" in /work*) {OLD_HOOK} ;; esac");
    for old in [OLD_HOOK, custom.as_str(), "lore context 2>/dev/null"] {
        let sb = Sandbox::new();
        std::fs::create_dir_all(sb.home().join(".claude")).unwrap();
        let v = serde_json::json!({"hooks": {"SessionStart": [
            {"matcher": "startup|resume|clear|compact", "hooks": [{"type": "command", "command": old}, {"type": "command", "command": "echo mine"}]}
        ]}});
        std::fs::write(sb.home().join(".claude/settings.json"), v.to_string()).unwrap();
        let out = install(&sb, &["--claude"]);
        assert!(out.status.success(), "{}", text(&out));
        assert!(
            text(&out).contains("swapped the old lore hook") && text(&out).contains(old),
            "the old command is printed: {}",
            text(&out)
        );
        let v = settings(&sb);
        let entry = &v["hooks"]["SessionStart"][0];
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert_eq!(entry["matcher"], "startup|resume|clear|compact", "the matcher is kept");
        assert!(entry["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("lore hook session-start"));
        assert_eq!(entry["hooks"][1]["command"], "echo mine", "the neighbour is kept");
        assert!(
            !v.to_string().contains("tail -150"),
            "the old hook is gone, so context isn't loaded twice"
        );
        assert_eq!(backups(&sb).len(), 1);
        assert!(std::fs::read_to_string(&backups(&sb)[0])
            .unwrap()
            .contains(old.split('"').next().unwrap()));
    }
}

#[test]
fn the_installer_refuses_a_settings_file_it_cannot_read() {
    let sb = Sandbox::new();
    std::fs::create_dir_all(sb.home().join(".claude")).unwrap();
    std::fs::write(sb.home().join(".claude/settings.json"), "{ \"hooks\": oops").unwrap();
    let out = install(&sb, &["--claude"]);
    assert!(text(&out).contains("not valid JSON"), "{}", text(&out));
    assert_eq!(
        std::fs::read_to_string(sb.home().join(".claude/settings.json")).unwrap(),
        "{ \"hooks\": oops",
        "a broken file is left exactly as it was"
    );
}

#[test]
fn verify_names_what_is_missing() {
    let sb = Sandbox::new();
    std::fs::create_dir_all(sb.home().join(".claude")).unwrap();
    let v = serde_json::json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "lore context 2>/dev/null"}]}]}});
    std::fs::write(sb.home().join(".claude/settings.json"), v.to_string()).unwrap();
    let out = install(&sb, &["--verify"]);
    assert!(!out.status.success());
    let t = text(&out);
    assert!(
        t.contains("✗ SessionStart") && t.contains("✗ Stop") && t.contains("older lore SessionStart hook"),
        "{t}"
    );
    assert_eq!(settings(&sb), v, "--verify writes nothing");
}

#[test]
fn merge_union_is_added_once() {
    let sb = Sandbox::unregistered();
    sb.write(".gitattributes", "*.png binary");
    let repo = sb.repo();
    let out = install(&sb, &["--merge-union", repo.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out));
    install(&sb, &["--merge-union", repo.to_str().unwrap()]);
    assert_eq!(
        sb.read(".gitattributes"),
        "*.png binary\nlore/log/*.md merge=union\nlore/log/sessions/**/*.md merge=union\nlore/CHANGELOG.md merge=union\n"
    );
}

#[test]
fn the_post_commit_hook_exists_and_writes_the_changelog() {
    let sb = Sandbox::new();
    sb.create_project("H");
    sb.git_init();
    let out = install(&sb, &["--hooks", sb.repo().to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out));
    sb.write("a.txt", "x");
    sb.git(&["add", "a.txt"]);
    sb.git(&["commit", "-qm", "add a", "-m", "with a body"]);
    let log = sb.read("lore/CHANGELOG.md");
    assert!(log.starts_with("# Changelog"), "{log}");
    assert!(log.contains("— add a\nwith a body\n"), "{log}");
}

#[test]
fn doctor_flags_code_linked_docs_whose_code_moved_on() {
    let sb = Sandbox::new();
    sb.create_project("D");
    sb.write("lib/cart/cart.dart", "class Cart {}\n");
    sb.git_init();
    let verified = sb.git(&["rev-parse", "--short", "HEAD"]).trim().to_string();
    sb.write(
        "lore/features/cart.md",
        &format!("---\npaths: [lib/cart/**]\nverified_at: {verified}\n---\n# Cart\n"),
    );
    sb.write(
        "lore/features/never.md",
        "---\npaths: [lib/x/**]\nverified_at: unverified\n---\n",
    );
    sb.write(
        "lore/features/bogus.md",
        "---\npaths: [lib/x/**]\nverified_at: deadbeef\n---\n",
    );
    let out = stdout(&sb.lore(&["doctor", "linked"]));
    assert!(!out.contains("cart.md"), "nothing changed yet: {out}");
    assert!(out.contains("never.md") && out.contains("never verified"), "{out}");
    assert!(out.contains("bogus.md") && out.contains("isn't a commit"), "{out}");
    sb.write("lib/cart/cart.dart", "class Cart { int total = 0; }\n");
    sb.git(&["commit", "-qam", "cart total"]);
    let out = stdout(&sb.lore(&["doctor", "linked"]));
    assert!(
        out.contains("cart.md") && out.contains("1 commit(s) touched lib/cart/**"),
        "{out}"
    );
}

#[test]
fn context_lists_nested_lore_projects() {
    let sb = Sandbox::new();
    sb.create_project("WS");
    for (dir, name) in [("projects/app", "app"), ("projects/lore", "tool")] {
        let p = sb.repo().join(dir);
        std::fs::create_dir_all(p.join("lore")).unwrap();
        std::fs::write(
            p.join("lore/config.yml"),
            format!("project: {name}\nsession: x\ndescription: d\nworking_dir: w\nlore_dir: l\nticket: t\n"),
        )
        .unwrap();
    }
    let out = stdout(&sb.lore(&["context"]));
    assert!(
        out.contains("projects/app  (app)") && out.contains("projects/lore  (tool)"),
        "{out}"
    );
}

#[test]
fn update_says_how_to_update_when_there_is_no_release() {
    let sb = Sandbox::new();
    let out = sb.lore(&["update"]);
    assert!(
        stdout(&out).contains("no published release") && stdout(&out).contains("install.sh"),
        "{}",
        stdout(&out)
    );
}
