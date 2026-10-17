// LOR-5: `lore conductor` with scripted fake workers (ADR 0001 test plan,
// layer 3). No model is ever called: the "builder" and "reviewer" are shell
// scripts that do one predictable thing.

mod common;

use common::{stdout, text, Sandbox};
use std::path::PathBuf;

struct Run {
    sb: Sandbox,
    uid: String,
}

impl Run {
    /// A git project whose check is "src/value.txt says 42", plus workers.
    fn new(builder: &str, reviewer: &str) -> Run {
        let sb = Sandbox::new();
        let uid = sb.create_project("C");
        sb.write("src/value.txt", "0\n");
        sb.write("tests/spec.sh", "grep -qx 42 src/value.txt\n");
        let r = Run { sb, uid };
        r.workers(builder, reviewer, 10, 20);
        r
    }

    fn workers(&self, builder: &str, reviewer: &str, timeout: u64, max_calls: u32) {
        let w = self.sb.root.join("workers");
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("builder.sh"), builder).unwrap();
        std::fs::write(w.join("reviewer.sh"), reviewer).unwrap();
        let config = self.sb.read("lore/config.yml");
        let base = config.split("conductor:").next().unwrap().to_string();
        self.sb.write(
            "lore/config.yml",
            &format!(
                "{base}conductor:\n  builder: fakebuilder\n  reviewer: fakereviewer\n  max_calls: {max_calls}\n  workers:\n    \
                 fakebuilder: {{ cmd: \"sh '{b}'\", timeout_secs: {timeout} }}\n    fakereviewer: {{ cmd: \"sh '{r}'\", timeout_secs: {timeout} }}\n",
                b = w.join("builder.sh").display(),
                r = w.join("reviewer.sh").display(),
            ),
        );
    }

    fn ticket(&self, extra: &[&str]) {
        let mut args = vec![
            "ticket",
            "add",
            "--name",
            "make it 42",
            "--status",
            "todo",
            "--verify",
            "spec: sh tests/spec.sh",
        ];
        args.extend_from_slice(extra);
        self.sb.lore(&args);
    }

    fn commit(&self) {
        if self.sb.repo().join(".git").exists() {
            self.sb.git(&["add", "-A"]);
            let _ = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "setup"])
                .current_dir(self.sb.repo())
                .output();
        } else {
            self.sb.git_init();
        }
    }

    fn conductor(&self, args: &[&str]) -> std::process::Output {
        let mut a = vec!["conductor"];
        a.extend_from_slice(args);
        self.sb.run(&a)
    }

    fn run_state(&self, id: &str) -> serde_json::Value {
        let p = self.sb.home().join(format!(".lore/runs/{}/{id}.json", self.uid));
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn worktree(&self, id: &str) -> PathBuf {
        PathBuf::from(self.run_state(id)["worktree"].as_str().unwrap())
    }

    fn stop_file(&self) -> PathBuf {
        self.sb.home().join(format!(".lore/runs/{}/STOP", self.uid))
    }
}

const BUILD_42: &str = "echo 42 > src/value.txt\n";
const APPROVE: &str = "echo approve > \"$LORE_VERDICT\"\n";

#[test]
fn a_ticket_goes_from_todo_to_done_on_its_own_branch() {
    let r = Run::new(BUILD_42, APPROVE);
    r.ticket(&[]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(stdout(&out).contains("C-1 done"), "{}", stdout(&out));
    assert_eq!(r.sb.status("C-1"), "done");
    assert_eq!(r.sb.ticket("C-1")["assigned_to"], "fakebuilder");
    assert_eq!(r.sb.ticket("C-1")["review"]["reviewer"], "fakereviewer");
    // The work is a commit on lore/c-1, not on main.
    let wt = r.worktree("C-1");
    assert_eq!(std::fs::read_to_string(wt.join("src/value.txt")).unwrap(), "42\n");
    assert_eq!(r.sb.read("src/value.txt"), "0\n", "main is untouched");
    let log = r.sb.git(&["log", "--oneline", "lore/c-1"]);
    assert!(
        log.contains("C-1: make it 42 (attempt 1, built by fakebuilder"),
        "{log}"
    );
    assert_eq!(r.run_state("C-1")["state"], "done");
    let events = std::fs::read_to_string(r.sb.home().join(".lore/events.jsonl")).unwrap();
    for step in [
        "conductor.start",
        "conductor.build",
        "conductor.inspect",
        "conductor.review",
        "conductor.done",
    ] {
        assert!(events.contains(step), "missing event {step}");
    }
}

#[test]
fn a_failed_attempt_gets_another_with_the_failure_in_the_brief() {
    let counter = std::env::temp_dir().join(format!("lore-c-{}", uuid::Uuid::new_v4()));
    let builder = format!(
        "if [ -f '{c}' ]; then echo 42 > src/value.txt; else touch '{c}'; echo 41 > src/value.txt; fi\n",
        c = counter.display()
    );
    let r = Run::new(&builder, APPROVE);
    r.ticket(&[]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(stdout(&out).contains("C-1 done"), "{}", text(&out));
    assert_eq!(r.sb.ticket("C-1")["attempts"], 1);
    let brief = std::fs::read_to_string(r.sb.home().join(format!(".lore/runs/{}/C-1.brief.md", r.uid))).unwrap();
    assert!(
        brief.contains("The last attempt failed") && brief.contains("spec"),
        "{brief}"
    );
    let _ = std::fs::remove_file(counter);
}

#[test]
fn a_builder_that_never_gets_it_right_is_blocked_at_max_attempts() {
    let r = Run::new("echo 41 > src/value.txt\n", APPROVE);
    r.ticket(&[]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(stdout(&out).contains("blocked"), "{}", text(&out));
    assert_eq!(r.sb.status("C-1"), "blocked");
    assert_eq!(r.sb.ticket("C-1")["attempts"], 2);
    assert_eq!(r.run_state("C-1")["state"], "blocked");
}

#[test]
fn a_hanging_builder_is_killed_at_its_timeout() {
    let r = Run::new("sleep 60\n", APPROVE);
    r.workers("sleep 60\n", APPROVE, 1, 20);
    r.ticket(&["--max-attempts", "1"]);
    r.commit();
    let t = std::time::Instant::now();
    let out = r.conductor(&["run"]);
    assert!(t.elapsed().as_secs() < 20, "took {:?}", t.elapsed());
    assert!(stdout(&out).contains("timed out"), "{}", text(&out));
    assert_eq!(r.sb.status("C-1"), "blocked");
}

#[test]
fn a_builder_that_weakens_a_protected_test_is_rejected() {
    let r = Run::new("echo 42 > src/value.txt\necho 'true' > tests/spec.sh\n", APPROVE);
    r.ticket(&["--protect", "tests/**"]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(stdout(&out).contains("protected files changed"), "{}", text(&out));
    assert_eq!(r.sb.status("C-1"), "blocked");
}

#[test]
fn a_worker_cannot_review_its_own_work() {
    let r = Run::new(BUILD_42, APPROVE);
    let config =
        r.sb.read("lore/config.yml")
            .replace("reviewer: fakereviewer", "reviewer: fakebuilder");
    r.sb.write("lore/config.yml", &config);
    r.ticket(&[]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("can't review its own work"), "{}", text(&out));
    assert_eq!(r.sb.status("C-1"), "todo", "nothing started");
}

#[test]
fn changes_requested_twice_blocks_the_ticket() {
    let r = Run::new(BUILD_42, "echo 'changes: name the constant' > \"$LORE_VERDICT\"\n");
    r.ticket(&[]);
    r.commit();
    r.conductor(&["run"]);
    assert_eq!(r.sb.status("C-1"), "blocked");
    let logs = r.sb.ticket("C-1")["logs"].to_string();
    assert!(logs.contains("name the constant"), "{logs}");
}

#[test]
fn a_reviewer_without_a_verdict_does_not_approve() {
    let r = Run::new(BUILD_42, "echo 'looks fine'\n");
    r.ticket(&["--max-attempts", "1"]);
    r.commit();
    r.conductor(&["run"]);
    assert_eq!(r.sb.status("C-1"), "blocked");
    assert!(r.sb.ticket("C-1")["logs"].to_string().contains("no verdict"));
}

#[test]
fn stop_halts_before_the_next_step_and_resume_carries_on() {
    // The builder sets STOP while it works: the run halts before inspecting.
    let r = Run::new(BUILD_42, APPROVE);
    let stop = r.stop_file();
    r.workers(
        &format!(
            "echo 42 > src/value.txt\nmkdir -p '{d}'\ntouch '{f}'\n",
            d = stop.parent().unwrap().display(),
            f = stop.display()
        ),
        APPROVE,
        10,
        20,
    );
    r.ticket(&[]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(stdout(&out).contains("stopped"), "{}", text(&out));
    assert_eq!(r.run_state("C-1")["state"], "stopped:inspecting");
    assert_eq!(r.sb.status("C-1"), "inprogress");

    // While STOP is set nothing starts, resume included.
    assert!(
        stdout(&r.conductor(&["resume"])).contains("Conductor") || r.run_state("C-1")["state"] == "stopped:inspecting"
    );
    r.conductor(&["stop", "--clear"]);
    assert!(!stop.exists());
    let out = r.conductor(&["resume"]);
    assert!(stdout(&out).contains("C-1 done"), "{}", text(&out));
    // The builder wasn't called again: one build commit.
    assert_eq!(
        r.sb.git(&["log", "--oneline", "lore/c-1"]).matches("built by").count(),
        1
    );
}

#[test]
fn stop_before_a_run_starts_nothing() {
    let r = Run::new(BUILD_42, APPROVE);
    r.ticket(&[]);
    r.commit();
    assert!(r.conductor(&["stop"]).status.success());
    let out = r.conductor(&["run"]);
    assert!(stdout(&out).contains("STOP file present"), "{}", text(&out));
    assert_eq!(r.sb.status("C-1"), "todo");
    assert!(stdout(&r.conductor(&["status"])).contains("STOP is set"));
}

#[test]
fn manual_items_park_the_ticket_and_the_loop_moves_on() {
    let r = Run::new(BUILD_42, APPROVE);
    r.ticket(&["--manual", "the 42 looks right on a phone", "--priority", "P0"]);
    r.ticket(&["--priority", "P1"]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(stdout(&out).contains("C-1 parked"), "{}", stdout(&out));
    assert!(stdout(&out).contains("C-2 done"), "the loop moved on: {}", stdout(&out));
    assert_eq!(r.sb.status("C-1"), "blocked");
    let approved = r.conductor(&["approve", "C-1", "--by", "jb"]);
    assert!(approved.status.success(), "{}", text(&approved));
    assert_eq!(r.sb.status("C-1"), "done");
}

#[test]
fn red_then_green_needs_a_red_baseline() {
    // Already 42: the regression check passes before anything changes.
    let r = Run::new(BUILD_42, APPROVE);
    r.sb.write("src/value.txt", "42\n");
    r.sb.lore(&[
        "ticket",
        "add",
        "--name",
        "regression",
        "--status",
        "todo",
        "--verify-red",
        "spec: sh tests/spec.sh",
    ]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(stdout(&out).contains("doesn't test the change"), "{}", text(&out));
    assert_eq!(r.sb.status("C-1"), "blocked");

    // A real red → green.
    let r = Run::new(BUILD_42, APPROVE);
    r.sb.lore(&[
        "ticket",
        "add",
        "--name",
        "regression",
        "--status",
        "todo",
        "--verify-red",
        "spec: sh tests/spec.sh",
    ]);
    r.commit();
    let out = r.conductor(&["run"]);
    assert!(stdout(&out).contains("baseline inspect #1 is red"), "{}", stdout(&out));
    assert_eq!(r.sb.status("C-1"), "done");
}

#[test]
fn next_takes_the_highest_priority_then_the_lowest_id() {
    let r = Run::new(BUILD_42, APPROVE);
    r.sb.lore(&["ticket", "add", "--name", "p2", "--status", "todo", "--priority", "P2"]);
    r.sb.lore(&["ticket", "add", "--name", "backlog p0", "--priority", "P0"]);
    r.sb.lore(&[
        "ticket",
        "add",
        "--name",
        "p1 later",
        "--status",
        "todo",
        "--priority",
        "P1",
    ]);
    r.sb.lore(&[
        "ticket",
        "add",
        "--name",
        "p1 first?",
        "--status",
        "todo",
        "--priority",
        "P1",
    ]);
    assert!(stdout(&r.conductor(&["next"])).starts_with("C-3"));
}

#[test]
fn the_call_cap_pauses_and_resume_finishes() {
    let r = Run::new(BUILD_42, APPROVE);
    r.ticket(&[]);
    r.commit();
    let out = r.conductor(&["run", "--max-calls", "1"]);
    assert!(stdout(&out).contains("call cap reached"), "{}", stdout(&out));
    assert_eq!(r.run_state("C-1")["state"], "reviewing");
    let out = r.conductor(&["resume"]);
    assert!(stdout(&out).contains("C-1 done"), "{}", text(&out));
}

#[test]
fn without_a_conductor_config_it_says_what_to_add() {
    let sb = Sandbox::new();
    sb.create_project("N");
    let out = sb.run(&["conductor", "run"]);
    assert!(!out.status.success());
    assert!(text(&out).contains("conductor:"), "{}", text(&out));
}
