// LOR-4 / ADR D1: `lore inspect` runs verify steps, records every run, knows
// Flutter and Wrangler, and never passes vacuously (F1, F3).
//
// Toolchains are faked: scripts named cargo/npm/flutter/dart/npx at the front
// of PATH append their arguments to calls.log and exit as told, so detection
// is tested without installing anything.

mod common;

use common::{stdout, text, Sandbox};
use std::os::unix::fs::PermissionsExt;
use std::process::Output;

fn fake(sb: &Sandbox, name: &str, exit: i32) {
    let bin = sb.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = sb.root.join("calls.log");
    let path = bin.join(name);
    std::fs::write(
        &path,
        format!("#!/bin/sh\necho \"{name} $*\" >> '{}'\nexit {exit}\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn calls(sb: &Sandbox) -> Vec<String> {
    std::fs::read_to_string(sb.root.join("calls.log"))
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

fn lore(sb: &Sandbox, args: &[&str]) -> Output {
    let path = format!("{}:{}", sb.root.join("bin").display(), std::env::var("PATH").unwrap());
    sb.cmd(args).env("PATH", path).output().unwrap()
}

fn records(sb: &Sandbox, id: &str) -> Vec<serde_json::Value> {
    let dir = sb.repo().join("lore/workspace/inspect").join(id);
    let mut v: Vec<serde_json::Value> = std::fs::read_dir(&dir)
        .map(|d| {
            d.map(|e| serde_json::from_str(&std::fs::read_to_string(e.unwrap().path()).unwrap()).unwrap())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|r| r["n"].as_u64());
    v
}

/// A git project holding `files`, with one started ticket.
fn project(files: &[(&str, &str)], ticket_flags: &[&str]) -> Sandbox {
    let sb = Sandbox::new();
    sb.create_project("I");
    for (f, c) in files {
        sb.write(f, c);
    }
    let mut add = vec!["ticket", "add", "--name", "t"];
    add.extend_from_slice(ticket_flags);
    sb.lore(&add);
    sb.git_init();
    sb.lore(&["ticket", "start", "I-1", "--agent", "builder"]);
    sb
}

#[test]
fn the_whole_gate_with_real_inspects() {
    // Tests first: the regression check is red until the fix lands.
    let sb = project(&[], &["--verify-red", "regression: test -f fixed.txt"]);
    let red = lore(&sb, &["inspect", "I-1"]);
    assert!(!red.status.success(), "{}", text(&red));
    assert!(text(&red).contains("regression"));
    assert_eq!(records(&sb, "I-1").len(), 1);
    assert_eq!(records(&sb, "I-1")[0]["ok"], false);
    sb.lore_fails(&["ticket", "done", "I-1"]);

    sb.write("fixed.txt", "the fix\n");
    sb.git(&["add", "-A"]);
    sb.git(&["commit", "-qm", "fix"]);
    let green = lore(&sb, &["inspect", "I-1"]);
    assert!(green.status.success(), "{}", text(&green));
    let r = &records(&sb, "I-1")[1];
    assert_eq!(r["n"], 2);
    assert_eq!(r["ok"], true);
    assert_eq!(r["head"].as_str().unwrap(), sb.git(&["rev-parse", "HEAD"]).trim());
    let check = r["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "regression")
        .unwrap();
    assert_eq!(check["kind"], "verify");
    assert_eq!(check["code"], 0);

    sb.lore(&["ticket", "review", "I-1", "--reviewer", "codex", "--approve"]);
    sb.lore(&["ticket", "done", "I-1"]);
    assert_eq!(sb.status("I-1"), "done");
}

#[test]
fn nothing_to_run_is_red_not_a_pass() {
    // F1: no Cargo.toml / package.json used to print "skipping" and pass.
    let sb = project(&[("README.md", "hi\n")], &[]);
    let out = lore(&sb, &["inspect", "I-1"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("no build system detected"), "{}", text(&out));
    assert!(text(&out).contains("--verify"), "says how to fix it");
}

#[test]
fn flutter_projects_are_analyzed_and_tested() {
    let sb = project(
        &[
            (
                "pubspec.yaml",
                "name: app\ndependencies:\n  flutter:\n    sdk: flutter\n",
            ),
            ("test/widget_test.dart", "void main() {}\n"),
        ],
        &[],
    );
    fake(&sb, "flutter", 0);
    let out = lore(&sb, &["inspect", "I-1"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(calls(&sb), vec!["flutter analyze", "flutter test"]);
}

#[test]
fn a_failing_flutter_test_is_red() {
    let sb = project(
        &[
            ("pubspec.yaml", "name: app\nflutter:\n  uses-material-design: true\n"),
            ("test/a_test.dart", ""),
        ],
        &[],
    );
    fake(&sb, "flutter", 1);
    let out = lore(&sb, &["inspect", "I-1"]);
    assert!(!out.status.success());
    let r = &records(&sb, "I-1")[0];
    assert_eq!(
        r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "build" && c["ok"] == false)
            .count(),
        2
    );
}

#[test]
fn plain_dart_packages_use_dart() {
    let sb = project(&[("pubspec.yaml", "name: pkg\nenvironment:\n  sdk: ^3.0.0\n")], &[]);
    fake(&sb, "dart", 0);
    assert!(lore(&sb, &["inspect", "I-1"]).status.success());
    assert_eq!(calls(&sb), vec!["dart analyze"], "no test/ dir, so no dart test");
}

#[test]
fn wrangler_workers_get_a_dry_run_and_their_npm_scripts() {
    let sb = project(
        &[
            ("wrangler.toml", "name = \"w\"\n"),
            ("package.json", r#"{"scripts":{"test":"vitest run"}}"#),
        ],
        &[],
    );
    fake(&sb, "npm", 0);
    fake(&sb, "npx", 0);
    assert!(lore(&sb, &["inspect", "I-1"]).status.success());
    let c = calls(&sb);
    assert_eq!(c[0], "npm test", "no build script, so no npm run build: {c:?}");
    assert!(
        c[1].starts_with("npx --yes wrangler deploy --dry-run --outdir"),
        "{c:?}"
    );
}

#[test]
fn verify_steps_run_in_their_cwd_with_their_timeout() {
    let sb = project(
        &[("app/marker", "x")],
        &[
            "--verify",
            "in-app: test -f marker",
            "--verify-cwd",
            "app",
            "--verify-timeout",
            "1",
        ],
    );
    assert!(lore(&sb, &["inspect", "I-1"]).status.success());
    sb.lore(&[
        "ticket",
        "edit",
        "I-1",
        "--verify",
        "slow: sleep 30",
        "--verify-timeout",
        "1",
    ]);
    let started = std::time::Instant::now();
    let out = lore(&sb, &["inspect", "I-1"]);
    assert!(!out.status.success());
    assert!(started.elapsed().as_secs() < 15, "the timeout killed it");
    let r = records(&sb, "I-1").pop().unwrap();
    let slow = r["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "slow")
        .unwrap()
        .clone();
    assert_eq!(slow["timed_out"], true, "{slow}");
}

#[test]
fn huge_verify_output_does_not_hang_and_is_trimmed_in_the_record() {
    let sb = project(&[], &["--verify", "noisy: yes line | head -n 200000"]);
    let out = lore(&sb, &["inspect", "I-1"]);
    assert!(out.status.success(), "{}", text(&out));
    let r = records(&sb, "I-1").pop().unwrap();
    let tail = r["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "noisy")
        .unwrap()["tail"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(tail.lines().count(), 40);
}

#[test]
fn a_dirty_tree_is_recorded_and_blocks_done() {
    let sb = project(&[("src/a.txt", "1")], &["--verify", "ok: true"]);
    sb.write("src/a.txt", "2 (uncommitted)");
    let out = lore(&sb, &["inspect", "I-1"]);
    assert!(out.status.success(), "a dirty tree doesn't fail the inspect itself");
    assert!(text(&out).contains("uncommitted"));
    let r = records(&sb, "I-1").pop().unwrap();
    assert_eq!(r["dirty"], serde_json::json!(["src/a.txt"]));
    sb.lore(&["ticket", "review", "I-1", "--reviewer", "codex", "--approve"]);
    let done = sb.lore_fails(&["ticket", "done", "I-1"]);
    assert!(text(&done).contains("uncommitted changes"), "{}", text(&done));
}

#[test]
fn json_output_is_the_record() {
    let sb = project(&[], &["--verify", "ok: true"]);
    let out = lore(&sb, &["inspect", "I-1", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["ticket"], "I-1");
    assert_eq!(v["ok"], true);
}

#[test]
fn inspect_is_an_event() {
    let sb = project(&[], &["--verify", "ok: true"]);
    lore(&sb, &["inspect", "I-1"]);
    let log = std::fs::read_to_string(sb.home().join(".lore/events.jsonl")).unwrap();
    let last: serde_json::Value = serde_json::from_str(log.lines().last().unwrap()).unwrap();
    assert_eq!(last["action"], "ticket.inspect");
    assert_eq!(last["ticket"], "I-1");
    assert!(last["detail"].as_str().unwrap().starts_with("#1 green"));
}
