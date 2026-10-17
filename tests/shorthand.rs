// Regression tests for ticket shorthands after `lore session attach`.
//
// The bug, as it happened on a second machine: a repo whose ticket.json says
// `"shorthand": "FML"` was attached; the session got an empty shorthand and
// config.yml kept the first machine's paths. `lore ticket add` then minted
// `-24`, and `lore edit project --shorthand FML` renamed every `FML-n` to
// `FMLFML-n`.
//
// Hermetic: every test runs the built binary with its own temp HOME and
// working directory — never the real ~/.lore.

use std::path::{Path, PathBuf};
use std::process::Command;

struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("lore-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("repo/lore/workspace")).unwrap();
        Sandbox { root }
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    fn ticket_json(&self) -> PathBuf {
        self.repo().join("lore/workspace/ticket.json")
    }

    /// A repo as it arrives from another machine: config.yml pointing at
    /// someone else's paths, ticket.json with a shorthand and two tickets.
    fn cloned_from_elsewhere(&self) {
        std::fs::write(
            self.repo().join("lore/config.yml"),
            "project: demo\nsession: 00000000-0000-0000-0000-000000000000\ndescription: d\n\
             working_dir: /Users/someone-else/demo\nlore_dir: /Users/someone-else/demo/lore\n\
             ticket: /Users/someone-else/demo/lore/workspace/ticket.json\n",
        )
        .unwrap();
        std::fs::write(self.ticket_json(), ticket_file("FML", &["FML-1", "FML-2"], 3)).unwrap();
    }

    fn lore(&self, args: &[&str]) -> std::process::Output {
        let out = Command::new(env!("CARGO_BIN_EXE_lore"))
            .args(args)
            .env("HOME", self.home())
            .current_dir(self.repo())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "lore {:?} failed:\n{}\n{}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn attach(&self) -> String {
        let out = self.lore(&["session", "attach", "--wrk-dir", self.repo().to_str().unwrap()]);
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        text.split_whitespace().nth(2).unwrap().to_string() // "Attached session <uid> to …"
    }

    fn ids(&self) -> Vec<String> {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(self.ticket_json()).unwrap()).unwrap();
        v["tickets"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn ticket_file(shorthand: &str, ids: &[&str], counter: u32) -> String {
    let tickets: Vec<String> = ids
        .iter()
        .map(|id| {
            format!(
                r#"{{"id":"{id}","name":"t","description":"","context":[],"plan":null,"status":"backlog","priority":"P2","tags":[],"source":"test","created":"2026-10-17","assigned_to":null,"started_at":null,"completed_at":null,"logs":[]}}"#
            )
        })
        .collect();
    format!(r#"{{"shorthand":"{shorthand}","tickets":[{}],"counter":{counter}}}"#, tickets.join(","))
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn attach_reads_the_shorthand_from_ticket_json() {
    let sb = Sandbox::new();
    sb.cloned_from_elsewhere();
    let uid = sb.attach();
    let session = read(&sb.home().join(format!(".lore/sessions/{uid}.yml")));
    assert!(session.contains("shorthand: FML"), "session file:\n{session}");
}

#[test]
fn attach_points_config_at_this_checkout() {
    let sb = Sandbox::new();
    sb.cloned_from_elsewhere();
    sb.attach();
    let config = read(&sb.repo().join("lore/config.yml"));
    assert!(!config.contains("someone-else"), "config.yml still points at the other machine:\n{config}");
    assert!(config.contains(sb.ticket_json().to_str().unwrap()), "config.yml:\n{config}");
}

#[test]
fn ticket_add_after_attach_mints_a_prefixed_id() {
    let sb = Sandbox::new();
    sb.cloned_from_elsewhere();
    let uid = sb.attach();
    sb.lore(&["ticket", "add", "--session", &uid[..8], "--name", "new one"]);
    assert_eq!(sb.ids(), vec!["FML-1", "FML-2", "FML-3"]);
}

#[test]
fn ticket_add_prefers_ticket_json_over_an_empty_session_shorthand() {
    // A session file written by an older lore, with the empty shorthand.
    let sb = Sandbox::new();
    sb.cloned_from_elsewhere();
    let uid = sb.attach();
    let path = sb.home().join(format!(".lore/sessions/{uid}.yml"));
    let session = read(&path).replace("shorthand: FML", "shorthand: ''");
    std::fs::write(&path, session).unwrap();

    sb.lore(&["ticket", "add", "--session", &uid[..8], "--name", "new one"]);
    assert_eq!(sb.ids().last().unwrap(), "FML-3");
}

#[test]
fn editing_the_shorthand_renames_ids_once() {
    let sb = Sandbox::new();
    sb.cloned_from_elsewhere();
    let uid = sb.attach();
    // Same shorthand: nothing to rename — this is the call that produced FMLFML-n.
    sb.lore(&["edit", "project", &uid[..8], "--shorthand", "FML"]);
    assert_eq!(sb.ids(), vec!["FML-1", "FML-2"]);
    // A real rename touches every id exactly once.
    sb.lore(&["edit", "project", &uid[..8], "--shorthand", "FL"]);
    assert_eq!(sb.ids(), vec!["FL-1", "FL-2"]);
}

#[test]
fn editing_the_shorthand_repairs_ids_minted_without_one() {
    let sb = Sandbox::new();
    sb.cloned_from_elsewhere();
    std::fs::write(sb.ticket_json(), ticket_file("FML", &["FML-1", "-2"], 3)).unwrap();
    let uid = sb.attach();
    sb.lore(&["edit", "project", &uid[..8], "--shorthand", "FML"]);
    assert_eq!(sb.ids(), vec!["FML-1", "FML-2"]);
}
