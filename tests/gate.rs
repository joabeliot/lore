// LOR-3 / ADR D1–D2: one transition function and a gated `done`.
//
// Before: `ticket done` had no gate and `ticket edit --status done` skipped
// everything (F2). Inspect records are written by hand here; tests/inspect.rs
// drives the same gate with real `lore inspect` runs.

mod common;

use common::{text, Sandbox};

/// A git project with one ticket, started by `builder`.
fn started(gate_flags: &[&str]) -> Sandbox {
    let sb = Sandbox::new();
    sb.create_project("G");
    sb.write("src/lib.rs", "pub fn f() {}\n");
    sb.write("tests/spec.rs", "#[test] fn t() {}\n");
    let mut add = vec!["ticket", "add", "--name", "gated"];
    add.extend_from_slice(gate_flags);
    sb.lore(&add);
    sb.git_init();
    sb.lore(&["ticket", "start", "G-1", "--agent", "builder"]);
    sb
}

fn head(sb: &Sandbox) -> String {
    sb.git(&["rev-parse", "HEAD"]).trim().to_string()
}

/// Write inspect record #n for G-1 the way `lore inspect` would.
fn record(sb: &Sandbox, n: u32, head: &str, ok: bool, verify: &[(&str, bool)]) {
    let checks: Vec<serde_json::Value> = verify
        .iter()
        .map(|(name, ok)| serde_json::json!({"name": name, "kind": "verify", "ok": ok, "code": if *ok {0} else {1}}))
        .collect();
    let protect_hash = sb.ticket("G-1")["protect_baseline"].as_str().unwrap_or("").to_string();
    let rec = serde_json::json!({
        "n": n, "ticket": "G-1", "at": "2026-10-17T00:00:00Z", "head": head,
        "dirty": [], "protect_hash": protect_hash, "ok": ok, "checks": checks,
    });
    sb.write(&format!("lore/workspace/inspect/G-1/{n}.json"), &rec.to_string());
}

fn approve(sb: &Sandbox) {
    sb.lore(&["ticket", "review", "G-1", "--reviewer", "codex", "--approve"]);
}

#[test]
fn done_cannot_be_reached_by_editing_or_adding() {
    let sb = started(&[]);
    let edit = sb.lore_fails(&["ticket", "edit", "G-1", "--status", "done"]);
    assert!(text(&edit).contains("lore ticket done"), "{}", text(&edit));
    sb.lore_fails(&["ticket", "add", "--name", "born done", "--status", "done"]);
    sb.lore(&["ticket", "add", "--name", "fresh"]);
    let skip = sb.lore_fails(&["ticket", "done", "G-2", "--force", "--reason", "nope"]);
    assert!(
        text(&skip).contains("start it first"),
        "even --force can't skip states: {}",
        text(&skip)
    );
    assert_eq!(sb.status("G-1"), "inprogress");
    assert_eq!(sb.status("G-2"), "backlog");
}

#[test]
fn done_without_evidence_lists_every_blocker_and_changes_nothing() {
    let sb = started(&["--manual", "looks right on a phone"]);
    let out = sb.lore_fails(&["ticket", "done", "G-1"]);
    let t = text(&out);
    assert!(t.contains("no inspect record"), "{t}");
    assert!(t.contains("no review"), "{t}");
    assert!(t.contains("manual item"), "{t}");
    assert_eq!(sb.status("G-1"), "inprogress");
}

#[test]
fn green_record_at_head_plus_independent_review_closes_it() {
    let sb = started(&[]);
    record(&sb, 1, &head(&sb), true, &[]);
    approve(&sb);
    assert_eq!(sb.status("G-1"), "review");
    let show = common::stdout(&sb.lore(&["ticket", "show", "G-1"]));
    assert!(show.contains("ready for `lore ticket done G-1`"), "{show}");
    sb.lore(&["ticket", "done", "G-1"]);
    assert_eq!(sb.status("G-1"), "done");
}

#[test]
fn a_red_record_or_a_moved_head_blocks_done() {
    let sb = started(&[]);
    record(&sb, 1, &head(&sb), false, &[("unit", false)]);
    approve(&sb);
    let red = sb.lore_fails(&["ticket", "done", "G-1"]);
    assert!(text(&red).contains("failed: unit"), "{}", text(&red));

    record(&sb, 2, &head(&sb), true, &[("unit", true)]);
    sb.write("src/lib.rs", "pub fn f() { /* changed after inspect */ }\n");
    sb.git(&["commit", "-qam", "later"]);
    let moved = sb.lore_fails(&["ticket", "done", "G-1"]);
    assert!(text(&moved).contains("inspect again"), "{}", text(&moved));
    assert!(
        text(&moved).contains("review again"),
        "the review is stale too: {}",
        text(&moved)
    );
}

#[test]
fn the_assignee_cannot_review_their_own_work() {
    let sb = started(&[]);
    let out = sb.lore_fails(&["ticket", "review", "G-1", "--reviewer", "builder", "--approve"]);
    assert!(text(&out).contains("can't review their own work"), "{}", text(&out));
    assert_eq!(sb.status("G-1"), "inprogress");
}

#[test]
fn changes_use_attempts_and_block_at_the_limit() {
    let sb = started(&[]);
    sb.lore(&[
        "ticket",
        "review",
        "G-1",
        "--reviewer",
        "codex",
        "--changes",
        "--notes",
        "missing a test",
    ]);
    assert_eq!(sb.status("G-1"), "inprogress");
    assert_eq!(sb.ticket("G-1")["attempts"], 1);
    sb.lore(&["ticket", "review", "G-1", "--reviewer", "codex", "--changes"]);
    assert_eq!(sb.status("G-1"), "blocked", "2 of 2 attempts used");
    // A human unblocks it; the gate still applies.
    sb.lore(&["ticket", "edit", "G-1", "--status", "inprogress"]);
    assert_eq!(sb.status("G-1"), "inprogress");
}

#[test]
fn manual_items_must_be_approved() {
    let sb = started(&["--manual", "copy reads well", "--manual", "works offline"]);
    record(&sb, 1, &head(&sb), true, &[]);
    approve(&sb);
    sb.lore(&["ticket", "approve", "G-1", "--item", "1", "--by", "jb"]);
    let one_left = sb.lore_fails(&["ticket", "done", "G-1"]);
    assert!(text(&one_left).contains("works offline"), "{}", text(&one_left));
    assert!(!text(&one_left).contains("copy reads well"));
    sb.lore(&["ticket", "approve", "G-1", "--by", "jb"]);
    sb.lore(&["ticket", "done", "G-1"]);
}

#[test]
fn a_changed_protected_test_blocks_done() {
    let sb = started(&["--protect", "tests/**"]);
    assert!(sb.ticket("G-1")["protect_baseline"].as_str().unwrap().len() == 64);
    sb.write("tests/spec.rs", "#[test] fn t() { /* weakened */ }\n");
    sb.git(&["commit", "-qam", "builder edits the test"]);
    record(&sb, 1, &head(&sb), true, &[]);
    approve(&sb);
    let out = sb.lore_fails(&["ticket", "done", "G-1"]);
    assert!(text(&out).contains("protected files changed"), "{}", text(&out));
}

#[test]
fn red_then_green_needs_to_have_been_red() {
    let sb = started(&["--verify-red", "regression: cargo test bug_17"]);
    record(&sb, 1, &head(&sb), true, &[("regression", true)]);
    approve(&sb);
    let never_red = sb.lore_fails(&["ticket", "done", "G-1"]);
    assert!(
        text(&never_red).contains("must be seen failing"),
        "{}",
        text(&never_red)
    );

    // Seen red first, then green: fine.
    std::fs::remove_dir_all(sb.repo().join("lore/workspace/inspect")).unwrap();
    record(&sb, 1, &head(&sb), false, &[("regression", false)]);
    record(&sb, 2, &head(&sb), true, &[("regression", true)]);
    sb.lore(&["ticket", "done", "G-1"]);
}

#[test]
fn force_needs_a_reason_and_is_logged_loudly() {
    let sb = started(&[]);
    let no_reason = sb.lore_fails(&["ticket", "done", "G-1", "--force"]);
    assert!(text(&no_reason).contains("--reason"));
    let out = sb.lore(&[
        "ticket",
        "done",
        "G-1",
        "--force",
        "--reason",
        "hotfix, inspected by hand",
    ]);
    assert!(text(&out).contains("FORCED"), "{}", text(&out));
    assert_eq!(sb.status("G-1"), "done");
    let logs = sb.ticket("G-1")["logs"].to_string();
    assert!(
        logs.contains("forced") && logs.contains("hotfix") && logs.contains("no inspect record"),
        "{logs}"
    );
    let events = std::fs::read_to_string(sb.home().join(".lore/events.jsonl")).unwrap();
    let last: serde_json::Value = serde_json::from_str(events.lines().last().unwrap()).unwrap();
    assert_eq!(last["result"], "forced");
}

#[test]
fn verify_steps_are_stored_on_the_ticket() {
    let sb = started(&[
        "--verify",
        "unit: cargo test",
        "--verify-red",
        "bug: cargo test bug_1",
        "--verify-cwd",
        "app",
    ]);
    let v = sb.ticket("G-1")["verify"].clone();
    assert_eq!(v[0]["name"], "unit");
    assert_eq!(v[0]["cmd"], "cargo test");
    assert_eq!(v[0]["expect"], "pass");
    assert_eq!(v[1]["expect"], "red_then_green");
    assert_eq!(v[1]["cwd"], "app");
    let dup = sb.lore_fails(&["ticket", "edit", "G-1", "--verify", "unit: npm test"]);
    assert!(text(&dup).contains("already has a verify step"));
    sb.lore_fails(&["ticket", "edit", "G-1", "--verify", "no colon here"]);
    sb.lore(&["ticket", "edit", "G-1", "--clear-verify", "--verify", "unit: npm test"]);
    assert_eq!(sb.ticket("G-1")["verify"].as_array().unwrap().len(), 1);
}
