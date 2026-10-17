// LOR-2 / ADR D4–D5: the event log, archive-on-close, explicit log targets.

mod common;

use common::{text, Sandbox};

fn events(sb: &Sandbox) -> Vec<serde_json::Value> {
    std::fs::read_to_string(sb.home().join(".lore/events.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not one JSON object per line ({e}): {l}")))
        .collect()
}

#[test]
fn every_mutating_command_appends_exactly_one_event_and_reads_append_none() {
    let sb = Sandbox::new();
    let uid = sb.create_project("EVT");
    let mut expect = vec!["project.create"];
    let steps: &[(&[&str], Option<&str>)] = &[
        (&["ticket", "add", "--name", "a"], Some("ticket.add")),
        (&["ticket", "list"], None),
        (&["ticket", "show", "EVT-1"], None),
        (&["ticket", "schedule", "EVT-1"], Some("ticket.schedule")),
        (&["ticket", "start", "EVT-1", "--agent", "agy"], Some("ticket.start")),
        (&["session", "status"], None),
        (&["recall"], None),
        (&["session", "log", "working on it"], Some("session.log")),
        (&["ticket", "edit", "EVT-1", "--priority", "P0"], Some("ticket.edit")),
        (
            &["ticket", "done", "EVT-1", "--force", "--reason", "test"],
            Some("ticket.done"),
        ),
        (&["edit", "project", "--description", "changed"], Some("project.edit")),
    ];
    for (args, action) in steps {
        let before = events(&sb).len();
        sb.lore(args);
        let after = events(&sb);
        match action {
            Some(a) => {
                assert_eq!(after.len(), before + 1, "{args:?} should append one event");
                assert_eq!(after.last().unwrap()["action"], *a);
                expect.push(a);
            }
            None => assert_eq!(after.len(), before, "{args:?} is read-only and should append nothing"),
        }
    }
    let all = events(&sb);
    assert_eq!(
        all.iter().map(|e| e["action"].as_str().unwrap()).collect::<Vec<_>>(),
        expect
    );
    let start = all.iter().find(|e| e["action"] == "ticket.start").unwrap();
    assert_eq!(start["ticket"], "EVT-1");
    assert_eq!(start["actor"], "agy", "the --agent is the actor");
    assert_eq!(start["session"], uid.as_str());
    assert_eq!(start["project"], "demo");
    for e in &all {
        let want = if e["action"] == "ticket.done" { "forced" } else { "ok" };
        assert_eq!(e["result"], want, "{e}");
    }
    assert!(chrono::DateTime::parse_from_rfc3339(all[0]["ts"].as_str().unwrap()).is_ok());
}

#[test]
fn a_failed_command_is_recorded_as_an_error() {
    let sb = Sandbox::new();
    sb.create_project("EVT");
    sb.lore_fails(&["ticket", "done", "EVT-404"]);
    let last = events(&sb).pop().unwrap();
    assert_eq!(last["action"], "ticket.done");
    assert_eq!(last["result"], "error");
    assert_eq!(last["ticket"], "EVT-404");
    assert!(last["detail"].as_str().unwrap().contains("not found"), "{last}");
}

#[test]
fn lore_actor_names_who_did_it() {
    let sb = Sandbox::new();
    sb.create_project("EVT");
    let out = sb
        .cmd(&["ticket", "add", "--name", "x"])
        .env("LORE_ACTOR", "conductor")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(events(&sb).last().unwrap()["actor"], "conductor");
}

#[test]
fn parallel_commands_write_whole_lines() {
    let sb = Sandbox::new();
    sb.create_project("PAR");
    let kids: Vec<_> = (0..12)
        .map(|i| {
            sb.cmd(&["ticket", "add", "--name", &format!("t{i}"), "--desc", &"y".repeat(3000)])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect();
    for mut k in kids {
        assert!(k.wait().unwrap().success());
    }
    assert_eq!(events(&sb).len(), 13);
}

#[test]
fn session_close_archives_instead_of_deleting() {
    let sb = Sandbox::new();
    let uid = sb.create_project("ARC");
    sb.lore(&["session", "close"]);
    assert!(!sb.home().join(format!(".lore/sessions/{uid}.yml")).exists());
    let archived: Vec<_> = std::fs::read_dir(sb.home().join(".lore/archive/sessions"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(archived.len(), 1);
    assert!(std::fs::read_to_string(&archived[0]).unwrap().contains(&uid));
    assert_eq!(events(&sb).last().unwrap()["action"], "session.close");
}

#[test]
fn session_log_refuses_to_guess_between_parallel_tickets() {
    let sb = Sandbox::new();
    sb.create_project("LOG");
    sb.lore(&["ticket", "add", "--name", "a"]);
    sb.lore(&["ticket", "add", "--name", "b"]);
    let none = sb.lore_fails(&["session", "log", "nothing active"]);
    assert!(text(&none).contains("--ticket"), "{}", text(&none));
    sb.lore(&["ticket", "start", "LOG-1", "--agent", "x"]);
    sb.lore(&["session", "log", "only one active"]);
    sb.lore(&["ticket", "start", "LOG-2", "--agent", "y"]);
    let two = sb.lore_fails(&["session", "log", "which one?"]);
    assert!(text(&two).contains("LOG-1, LOG-2"), "{}", text(&two));
    sb.lore(&["session", "log", "for b", "--ticket", "LOG-2"]);
    let logs = |id: &str| -> Vec<String> {
        sb.ticket(id)["logs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["event"] == "log")
            .map(|l| l["detail"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(logs("LOG-1"), vec!["only one active"]);
    assert_eq!(logs("LOG-2"), vec!["for b"]);
}

#[test]
fn lore_events_shows_the_tail_and_filters() {
    let sb = Sandbox::new();
    sb.create_project("EVT");
    sb.lore(&["ticket", "add", "--name", "a"]);
    sb.lore(&["ticket", "add", "--name", "b"]);
    let before = events(&sb).len();
    let out = common::stdout(&sb.lore(&["events", "--ticket", "EVT-2", "--json"]));
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.contains("EVT-2"));
    assert_eq!(events(&sb).len(), before, "reading the log isn't an event");
}
