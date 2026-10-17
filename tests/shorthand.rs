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

mod common;

use common::{ticket_file, Sandbox};
use std::path::Path;

trait Cloned {
    fn cloned_from_elsewhere(&self);
    fn attach(&self) -> String;
}

impl Cloned for Sandbox {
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

    fn attach(&self) -> String {
        let out = self.lore(&["session", "attach", "--wrk-dir", self.repo().to_str().unwrap()]);
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        text.split_whitespace().nth(2).unwrap().to_string() // "Attached session <uid> to …"
    }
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
fn attach_leaves_the_committed_config_alone() {
    // config.yml is committed; rewriting it on attach dirtied every clone.
    let sb = Sandbox::new();
    sb.cloned_from_elsewhere();
    let before = read(&sb.repo().join("lore/config.yml"));
    let uid = sb.attach();
    assert_eq!(read(&sb.repo().join("lore/config.yml")), before);
    // …and the project's own uuid names it here too.
    assert_eq!(uid, "00000000-0000-0000-0000-000000000000");
    // Ticket commands still act on this checkout, not /Users/someone-else.
    sb.lore(&["ticket", "add", "--session", &uid[..8], "--name", "here"]);
    assert_eq!(sb.ids().last().unwrap(), "FML-3");
}

#[test]
fn attaching_twice_is_a_no_op() {
    let sb = Sandbox::new();
    sb.cloned_from_elsewhere();
    let first = sb.attach();
    let second = sb.attach();
    assert_eq!(first, second);
    assert_eq!(std::fs::read_dir(sb.home().join(".lore/sessions")).unwrap().count(), 1);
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
