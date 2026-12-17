// `lore sync`: lore leaves the machine, and nothing else is committed with it.

mod common;
use common::*;
use serde_json::json;

fn with_remote() -> (Sandbox, std::path::PathBuf) {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let remote = sb.root.join("remote.git");
    std::process::Command::new("git")
        .args(["init", "-q", "--bare", remote.to_str().unwrap()])
        .output()
        .unwrap();
    sb.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    sb.git(&["push", "-q", "-u", "origin", "main"]);
    (sb, remote)
}

fn git_in(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `git commit` needs an identity; the sandbox's git config has only user.name/email locally.
fn sync(sb: &Sandbox, args: &[&str]) -> std::process::Output {
    let mut a = vec!["sync"];
    a.extend_from_slice(args);
    sb.run(&a)
}

#[test]
fn sync_commits_only_lore_and_push_sends_it() {
    let (sb, remote) = with_remote();
    sb.lore(&["log", "add", "--kind", "decision", "one file per session"]);
    sb.write("src/wip.rs", "half-finished work\n");
    sb.write("staged.txt", "staged but not lore\n");
    sb.git(&["add", "staged.txt"]);

    let out = sync(&sb, &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        stdout(&out).contains("Committed 1 lore file(s) as ") && stdout(&out).contains("not pushed"),
        "{}",
        text(&out)
    );
    let subject = sb.git(&["log", "-1", "--format=%s"]);
    assert_eq!(subject.trim(), "lore: session log and state (joabeliot) [skip ci]");
    let changed = sb.git(&["show", "--name-only", "--format=", "HEAD"]);
    assert!(
        changed.trim().starts_with("lore/log/sessions/") && changed.trim().lines().count() == 1,
        "only lore: {changed}"
    );
    let status = sb.git(&["status", "--porcelain"]);
    assert!(
        status.contains("A  staged.txt") && status.contains("?? src/"),
        "the rest is as it was:\n{status}"
    );
    assert_eq!(git_in(&remote, &["rev-list", "--count", "main"]), "1", "not pushed yet");

    // Nothing new: --push sends the commit made before.
    let out = sync(&sb, &["--push"]);
    assert!(stdout(&out).contains("Pushed to origin/main"), "{}", text(&out));
    assert_eq!(git_in(&remote, &["rev-list", "--count", "main"]), "2");
    let out = sync(&sb, &["--push"]);
    assert!(stdout(&out).contains("nothing to do"), "{}", text(&out));

    // And in one go, with a message.
    sb.lore(&["log", "add", "another"]);
    let out = sync(&sb, &["--push", "--message", "lore: handoff"]);
    assert!(stdout(&out).contains("and pushed to origin/main"), "{}", text(&out));
    assert_eq!(git_in(&remote, &["log", "-1", "--format=%s", "main"]), "lore: handoff");
}

#[test]
fn sync_refuses_mid_merge_and_says_when_there_is_no_upstream() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    sb.lore(&["log", "add", "x"]);
    let out = sync(&sb, &["--push"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("has no upstream"), "{}", text(&out));
    assert_eq!(
        sb.git(&["status", "--porcelain", "--", "lore"]).trim(),
        "",
        "the commit was still made"
    );

    sb.lore(&["log", "add", "--actor", "someone-else", "y"]);
    std::fs::write(
        sb.repo().join(".git/MERGE_HEAD"),
        "0000000000000000000000000000000000000000\n",
    )
    .unwrap();
    let out = sync(&sb, &[]);
    assert!(
        !out.status.success() && text(&out).contains("middle of a merge"),
        "{}",
        text(&out)
    );
    assert!(
        !sb.git(&["status", "--porcelain", "--", "lore"]).trim().is_empty(),
        "nothing was committed"
    );
}

#[test]
fn sync_outside_a_project_or_a_repo_is_harmless() {
    let sb = Sandbox::unregistered();
    let out = sync(&sb, &[]);
    assert!(
        !out.status.success() && text(&out).contains("not a git repository"),
        "{}",
        text(&out)
    );
    let elsewhere = sb.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    assert!(sb.run_in(&elsewhere, &["sync", "--push"]).status.success());
}

#[test]
fn autosync_is_off_by_default_and_pushes_each_turn_when_asked() {
    let (sb, remote) = with_remote();
    sb.hook("user-prompt", "s-1", json!({"prompt":"do the thing"}));
    sb.hook("stop", "s-1", json!({"last_assistant_message":"done"}));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !sb.git(&["status", "--porcelain", "--", "lore"]).trim().is_empty(),
        "off by default: nothing committed"
    );

    let payload = json!({"session_id":"s-1","cwd":sb.repo(),"last_assistant_message":"done again"}).to_string();
    let out = sb.run_stdin(&["hook", "stop"], &payload, &[("LORE_AUTOSYNC", "push")]);
    assert!(out.status.success() && out.stdout.is_empty(), "{}", text(&out));
    // The sync runs behind the hook; give it a moment.
    for _ in 0..100 {
        if git_in(&remote, &["rev-list", "--count", "main"]) == "2" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(
        git_in(&remote, &["rev-list", "--count", "main"]),
        "2",
        "the turn's log reached the remote"
    );
    assert!(git_in(&remote, &["show", "--name-only", "--format=", "main"]).starts_with("lore/log/sessions/"));

    // From another machine, takeover now sees the session.
    let laptop = sb.root.join("laptop");
    std::process::Command::new("git")
        .args(["clone", "-q", remote.to_str().unwrap(), laptop.to_str().unwrap()])
        .output()
        .unwrap();
    let out = sb.run_in(&laptop, &["takeover"]);
    assert!(
        stdout(&out).contains("do the thing") && stdout(&out).contains("said: done again"),
        "{}",
        text(&out)
    );
}
