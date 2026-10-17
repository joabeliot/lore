// LOR-7 audit remainders: the installer's hooks, `lore doctor linked`,
// nested lores in `lore context`, and `lore update` telling the truth.

mod common;

use common::{stdout, text, Sandbox};
use std::process::Command;

fn install(sb: &Sandbox, args: &[&str]) -> std::process::Output {
    Command::new("bash")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/install.sh"))
        .args(args)
        .env("HOME", sb.home())
        .output()
        .unwrap()
}

fn settings(sb: &Sandbox) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(sb.home().join(".claude/settings.json")).unwrap()).unwrap()
}

const OLD_HOOK: &str = "if [ -d \"lore\" ]; then echo \"=== Project lore auto-loaded by global hook ===\"; echo \"\"; echo \"--- lore/GUARDRAILS.md ---\"; cat lore/GUARDRAILS.md 2>/dev/null; echo \"\"; echo \"--- lore/CONTEXT.md (last 150 lines) ---\"; tail -150 lore/CONTEXT.md 2>/dev/null; fi";

#[test]
fn the_installer_writes_a_lore_context_hook() {
    let sb = Sandbox::new();
    std::fs::create_dir_all(sb.home().join(".claude")).unwrap();
    let out = install(&sb, &["--claude"]);
    assert!(out.status.success(), "{}", text(&out));
    let cmd = settings(&sb)["hooks"]["SessionStart"][0]["hooks"][0]["command"].clone();
    assert_eq!(cmd, "lore context 2>/dev/null");
    // Twice is a no-op.
    install(&sb, &["--claude"]);
    assert_eq!(settings(&sb)["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
}

#[test]
fn the_installer_upgrades_its_own_old_hook_and_leaves_custom_ones_alone() {
    let sb = Sandbox::new();
    std::fs::create_dir_all(sb.home().join(".claude")).unwrap();
    let old = serde_json::json!({"hooks": {"SessionStart": [{"matcher": "startup|resume|clear|compact", "hooks": [{"type": "command", "command": OLD_HOOK}]}]}});
    std::fs::write(sb.home().join(".claude/settings.json"), old.to_string()).unwrap();
    let out = install(&sb, &["--claude"]);
    assert!(text(&out).contains("Upgraded"), "{}", text(&out));
    assert_eq!(
        settings(&sb)["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        "lore context 2>/dev/null"
    );

    let custom = format!("case \"$PWD\" in /work*) {OLD_HOOK} ;; esac");
    let sb2 = Sandbox::new();
    std::fs::create_dir_all(sb2.home().join(".claude")).unwrap();
    let v = serde_json::json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": custom}]}]}});
    std::fs::write(sb2.home().join(".claude/settings.json"), v.to_string()).unwrap();
    let out = install(&sb2, &["--claude"]);
    assert!(text(&out).contains("not touching it"), "{}", text(&out));
    assert_eq!(
        settings(&sb2)["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        custom.as_str()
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
