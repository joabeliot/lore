// LOR-18: the two commands that destroyed project memory.
//
// - `lore delete project` removed the whole lore/ folder with no prompt,
//   though the docs said project files were kept.
// - Re-running `lore create project` on an existing project wrote a fresh,
//   empty ticket.json over the real one.

mod common;

use common::{text, Sandbox};

#[test]
fn delete_project_unregisters_but_keeps_lore() {
    let sb = Sandbox::new();
    let uid = sb.create_project("DEL");
    sb.lore(&["ticket", "add", "--session", &uid[..8], "--name", "keep me"]);
    sb.write("lore/CONTEXT.md", "# precious\n");

    sb.lore(&["delete", "project", &uid[..8]]);

    assert!(
        !sb.home().join(format!(".lore/sessions/{uid}.yml")).exists(),
        "session file should be gone"
    );
    assert_eq!(sb.read("lore/CONTEXT.md"), "# precious\n");
    assert_eq!(sb.ids(), vec!["DEL-1"]);
}

#[test]
fn purge_needs_the_project_name_to_confirm() {
    let sb = Sandbox::new();
    let uid = sb.create_project("DEL");
    // stdin isn't a terminal here, so nothing can be typed: refuse.
    let out = sb.lore_fails(&["delete", "project", &uid[..8], "--purge"]);
    assert!(text(&out).contains("--confirm"), "{}", text(&out));
    assert!(sb.lore_dir().exists());

    let wrong = sb.lore_fails(&["delete", "project", &uid[..8], "--purge", "--confirm", "other"]);
    assert!(text(&wrong).contains("demo"), "{}", text(&wrong));
    assert!(sb.lore_dir().exists());
    assert!(
        sb.home().join(format!(".lore/sessions/{uid}.yml")).exists(),
        "a refused purge changes nothing"
    );
}

#[test]
fn purge_moves_lore_to_the_trash_not_the_void() {
    let sb = Sandbox::new();
    let uid = sb.create_project("DEL");
    sb.write("lore/CONTEXT.md", "# precious\n");
    let out = sb.lore(&["delete", "project", &uid[..8], "--purge", "--confirm", "demo"]);
    assert!(!sb.lore_dir().exists());
    let trash = sb.home().join(".lore/trash");
    let kept: Vec<_> = std::fs::read_dir(&trash).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        std::fs::read_to_string(kept[0].join("CONTEXT.md")).unwrap(),
        "# precious\n"
    );
    assert!(
        text(&out).contains(kept[0].to_str().unwrap()),
        "says where it went: {}",
        text(&out)
    );
}

#[test]
fn create_project_on_an_existing_project_refuses() {
    let sb = Sandbox::new();
    let uid = sb.create_project("DUP");
    sb.lore(&["ticket", "add", "--session", &uid[..8], "--name", "keep me"]);
    let before = std::fs::read_to_string(sb.ticket_json()).unwrap();
    let config_before = sb.read("lore/config.yml");

    let repo = sb.repo();
    let out = sb.lore_fails(&[
        "create",
        "project",
        "--name",
        "demo",
        "--description",
        "again",
        "--wrk-dir",
        repo.to_str().unwrap(),
        "--shorthand",
        "DUP",
    ]);
    assert!(
        text(&out).contains("session attach"),
        "points at the right command: {}",
        text(&out)
    );
    assert_eq!(std::fs::read_to_string(sb.ticket_json()).unwrap(), before);
    assert_eq!(sb.read("lore/config.yml"), config_before);
    let sessions = std::fs::read_dir(sb.home().join(".lore/sessions")).unwrap().count();
    assert_eq!(sessions, 1, "no second session registered");
}

#[test]
fn create_project_keeps_a_ticket_file_that_has_no_config() {
    // A lore/ copied in without config.yml (or one deleted by hand): the
    // tickets are the valuable part, so they're kept.
    let sb = Sandbox::new();
    std::fs::write(sb.ticket_json(), common::ticket_file("OLD", &["OLD-1", "OLD-2"], 3)).unwrap();
    let uid = sb.create_project("OLD");
    assert_eq!(sb.ids(), vec!["OLD-1", "OLD-2"]);
    sb.lore(&["ticket", "add", "--session", &uid[..8], "--name", "next"]);
    assert_eq!(sb.ids(), vec!["OLD-1", "OLD-2", "OLD-3"]);
}

#[test]
fn create_project_refuses_a_shorthand_that_contradicts_existing_tickets() {
    let sb = Sandbox::new();
    std::fs::write(sb.ticket_json(), common::ticket_file("OLD", &["OLD-1"], 2)).unwrap();
    let repo = sb.repo();
    let out = sb.lore_fails(&[
        "create",
        "project",
        "--name",
        "demo",
        "--description",
        "d",
        "--wrk-dir",
        repo.to_str().unwrap(),
        "--shorthand",
        "NEW",
    ]);
    assert!(text(&out).contains("OLD"), "{}", text(&out));
    assert_eq!(sb.ids(), vec!["OLD-1"]);
}
