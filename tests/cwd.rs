// LOR-13: every command finds its project from the cwd, like git.
//
// Flock: `lore ticket done FLK-82` failed from a subfolder (the id was taken
// as the session), and on any other machine every command said "No session
// found" because config.yml's uuid only existed where it was created.

mod common;

use common::{stdout, text, ticket_file, Sandbox};

fn sub(sb: &Sandbox) -> std::path::PathBuf {
    let d = sb.repo().join("src/deep/er");
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn ticket_commands_work_from_a_subfolder_with_just_the_id() {
    let sb = Sandbox::new();
    sb.create_project("CWD");
    let d = sub(&sb);
    let ok = |args: &[&str]| {
        let out = sb.run_in(&d, args);
        assert!(out.status.success(), "lore {args:?}: {}", text(&out));
        out
    };
    ok(&["ticket", "add", "--name", "one"]);
    ok(&["ticket", "schedule", "CWD-1"]);
    ok(&["ticket", "start", "CWD-1", "--agent", "claude"]);
    ok(&["ticket", "edit", "CWD-1", "--name", "renamed"]);
    ok(&["session", "log", "hello from a subfolder"]);
    let show = ok(&["ticket", "show", "CWD-1"]);
    assert!(stdout(&show).contains("renamed"), "{}", stdout(&show));
    assert!(stdout(&ok(&["session", "status"])).contains("In Progress: 1"));
    assert!(stdout(&ok(&["recall"])).contains("CWD"));
    ok(&["ticket", "done", "CWD-1", "--force", "--reason", "cwd test"]);
    assert_eq!(sb.status("CWD-1"), "done");
    assert_eq!(
        sb.ticket("CWD-1")["logs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["event"] == "log")
            .count(),
        1
    );
}

#[test]
fn the_old_session_first_form_still_works() {
    let sb = Sandbox::new();
    let uid = sb.create_project("OLD");
    sb.lore(&["ticket", "add", "--name", "one"]);
    let elsewhere = sb.root.clone();
    let out = sb.run_in(&elsewhere, &["ticket", "start", &uid[..8], "OLD-1", "--agent", "a"]);
    assert!(out.status.success(), "{}", text(&out));
    let out = sb.run_in(&elsewhere, &["session", "log", &uid[..8], "a message"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(sb.status("OLD-1"), "inprogress");
}

#[test]
fn an_explicit_session_beats_the_cwd() {
    let a = Sandbox::new();
    a.create_project("AAA");
    a.lore(&["ticket", "add", "--name", "in a"]);
    // A second project registered in the same HOME.
    let b_repo = a.root.join("b");
    std::fs::create_dir_all(b_repo.join("lore/workspace")).unwrap();
    let out = a.lore(&[
        "create",
        "project",
        "--name",
        "bee",
        "--description",
        "b",
        "--wrk-dir",
        b_repo.to_str().unwrap(),
        "--shorthand",
        "BBB",
    ]);
    let b_uid = stdout(&out)
        .lines()
        .find_map(|l| l.strip_prefix("Session UUID: "))
        .unwrap()
        .trim()
        .to_string();
    // From inside A, --session B adds to and lists B.
    a.lore(&["ticket", "add", "--session", &b_uid[..8], "--name", "in b"]);
    let listed = a.lore(&["ticket", "list", "--session", &b_uid[..8]]);
    assert!(stdout(&listed).contains("BBB-1"), "{}", stdout(&listed));
    assert!(!stdout(&listed).contains("AAA-1"));
}

#[test]
fn an_unregistered_clone_works_without_attach() {
    // Another machine's clone: nothing in this HOME knows about it.
    let sb = Sandbox::new();
    std::fs::write(
        sb.repo().join("lore/config.yml"),
        "project: demo\nsession: 514ee393-b9c3-4b02-a4ba-c852c42dea0b\ndescription: d\n\
         working_dir: /Users/someone-else/demo\nlore_dir: /Users/someone-else/demo/lore\n\
         ticket: /Users/someone-else/demo/lore/workspace/ticket.json\n",
    )
    .unwrap();
    std::fs::write(sb.ticket_json(), ticket_file("LOR", &["LOR-1"], 2)).unwrap();
    let config_before = sb.read("lore/config.yml");

    sb.lore(&["ticket", "add", "--name", "from a clone"]);
    sb.lore(&["ticket", "start", "LOR-2", "--agent", "claude"]);
    assert_eq!(sb.ids(), vec!["LOR-1", "LOR-2"]);
    // The uuid prefix the project's docs quote works too.
    let listed = sb.lore(&["ticket", "list", "--session", "514ee393"]);
    assert!(stdout(&listed).contains("LOR-2"));
    let recall = sb.lore(&["recall"]);
    assert!(stdout(&recall).contains("Registered:  no"), "{}", stdout(&recall));
    assert_eq!(sb.read("lore/config.yml"), config_before, "config.yml untouched");
    assert!(
        !sb.home().join(".lore/sessions").exists()
            || std::fs::read_dir(sb.home().join(".lore/sessions")).unwrap().count() == 0
    );
}

#[test]
fn outside_any_project_the_error_says_what_to_do() {
    let sb = Sandbox::new();
    let out = sb.run_in(&sb.root, &["ticket", "list"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("Not inside a lore project"), "{}", text(&out));
}
