// `lore hook <event>`: a Claude Code session logs itself, and `lore takeover`
// can pick it up from the pushed files alone.

mod common;
use common::*;
use serde_json::json;

const SID: &str = "00893aaf-19fa-41d2-8238-13269b9b3ca0";

fn session_file(sb: &Sandbox) -> String {
    let files = sb.session_logs();
    assert_eq!(files.len(), 1, "one file per session: {files:?}");
    std::fs::read_to_string(&files[0]).unwrap()
}

/// A whole session: start, a prompt, edits, commands, a commit, stop, end.
fn run_session(sb: &Sandbox) {
    let repo = sb.repo().to_string_lossy().to_string();
    let out = sb.hook(
        "session-start",
        SID,
        json!({"hook_event_name":"SessionStart","source":"startup","model":"claude-fable-5-2"}),
    );
    assert!(out.status.success(), "{}", text(&out));
    sb.hook("user-prompt", SID, json!({"hook_event_name":"UserPromptSubmit","prompt":"add the actor rule\nand use API_KEY=sk_live_51HxYzAbCdEfGhIjKlMn for the test"}));
    sb.hook("post-tool", SID, json!({"hook_event_name":"PostToolUse","tool_name":"Read","tool_input":{"file_path":format!("{repo}/src/actor.rs")},"tool_response":{}}));
    sb.hook("post-tool", SID, json!({"hook_event_name":"PostToolUse","tool_name":"Edit","tool_input":{"file_path":format!("{repo}/src/actor.rs"),"old_string":"OLD BODY","new_string":"NEW BODY\nline two"},"tool_response":{}}));
    sb.write("notes.md", "one\ntwo\n");
    sb.hook("post-tool", SID, json!({"hook_event_name":"PostToolUse","tool_name":"Write","tool_input":{"file_path":format!("{repo}/notes.md"),"content":"one\ntwo\n"},"tool_response":{"filePath":format!("{repo}/notes.md"),"type":"create"}}));
    sb.hook("post-tool-failure", SID, json!({"hook_event_name":"PostToolUseFailure","tool_name":"Bash","tool_input":{"command":"cargo test"},"error":"Exit code 101\nerror[E0425]: cannot find value `x`\nOUTPUT BODY LINE","is_interrupt":false}));
    sb.hook("post-tool", SID, json!({"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"cargo test"},"tool_response":{"stdout":"OUTPUT BODY LINE\ntest result: ok","stderr":"","interrupted":false}}));
    sb.hook("post-tool", SID, json!({"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"git commit -am 'actor rule'"},"tool_response":{"stdout":"[main 1a2b3c4] actor rule\n 1 file changed","stderr":"","interrupted":false}}));
    sb.hook("post-tool", SID, json!({"hook_event_name":"PostToolUse","tool_name":"Edit","agent_id":"a1","agent_type":"Explore","tool_input":{"file_path":format!("{repo}/src/sub.rs"),"old_string":"a","new_string":"b"},"tool_response":{}}));
    let out = sb.hook("stop", SID, json!({"hook_event_name":"Stop","stop_hook_active":false,"last_assistant_message":"Done: the actor rule is in.\nNext: wire the installer."}));
    assert!(
        out.stdout.is_empty(),
        "Stop's stdout is parsed by Claude Code: {}",
        text(&out)
    );
}

#[test]
fn a_session_writes_its_own_log_in_an_unregistered_repo() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    run_session(&sb);
    let out = sb.hook(
        "session-end",
        SID,
        json!({"hook_event_name":"SessionEnd","reason":"prompt_input_exit"}),
    );
    assert!(out.status.success() && out.stdout.is_empty(), "{}", text(&out));

    let file = session_file(&sb);
    let name = sb.session_logs()[0].file_name().unwrap().to_string_lossy().to_string();
    assert!(name.ends_with("-joabeliot-00893aaf.md"), "{name}");
    for want in [
        "session: 00893aaf-19fa-41d2-8238-13269b9b3ca0",
        "actor: joabeliot Claude (Fable)",
        "user: joabeliot",
        "model: claude-fable-5-2",
        "machine: testbox",
        "branch: main",
    ] {
        assert!(file.contains(want), "front matter lacks {want:?}:\n{file}");
    }

    let entries = sb.log_json(&[]);
    let line = |i: usize| {
        (
            entries[i]["kind"].as_str().unwrap(),
            entries[i]["actor"].as_str().unwrap(),
            entries[i]["text"].as_str().unwrap(),
        )
    };
    let agent = "joabeliot Claude (Fable)";
    assert_eq!(line(0).0, "agent");
    assert!(
        line(0)
            .2
            .starts_with("session started (startup): model claude-fable-5-2, branch main @ "),
        "{}",
        line(0).2
    );
    assert!(line(0).2.ends_with("machine testbox"), "{}", line(0).2);
    // The prompt is the user's, verbatim but for the secret.
    assert_eq!(
        line(1),
        (
            "user",
            "joabeliot",
            "add the actor rule\nand use API_KEY=<redacted> for the test"
        )
    );
    // The Read is skipped; edits are paths and counts.
    assert_eq!(line(2), ("tool", agent, "edit src/actor.rs (+2 -1)"));
    assert_eq!(line(3), ("tool", agent, "write notes.md (2 lines, new file)"));
    assert_eq!(
        line(4),
        (
            "tool",
            agent,
            "$ cargo test\n→ tests failed, exit 101: error[E0425]: cannot find value `x`"
        )
    );
    assert_eq!(line(5), ("tool", agent, "$ cargo test\n→ tests passed"));
    assert_eq!(
        line(6),
        (
            "tool",
            agent,
            "$ git commit -am 'actor rule'\n→ commit 1a2b3c4 on main: actor rule"
        )
    );
    assert_eq!(line(7), ("tool", agent, "[Explore] edit src/sub.rs (+1 -1)"));
    let summary = line(8).2;
    assert_eq!(line(8).0, "agent");
    assert!(
        summary.starts_with("turn summary: changed 3 files (src/actor.rs, notes.md, src/sub.rs); ran 3 commands (1 failed); test runs: 1 passed, 1 failed (last passed); committed 1a2b3c4.\ngit: main @ "),
        "{summary}"
    );
    assert!(
        summary.contains(" uncommitted, no upstream\nsaid: Done: the actor rule is in.\nNext: wire the installer."),
        "{summary}"
    );
    assert!(
        line(9).2.starts_with("session ended (prompt_input_exit)\ngit: main @ "),
        "{}",
        line(9).2
    );
    assert_eq!(entries.len(), 10);
    assert!(entries.iter().all(|e| e["session"] == SID));

    // Never file contents, never command output.
    for leaked in ["OLD BODY", "NEW BODY", "OUTPUT BODY", "sk_live_51"] {
        assert!(!file.contains(leaked), "{leaked} leaked:\n{file}");
    }
    // Nothing outside <repo>/lore and ~/.lore.
    assert!(sb.home().join(format!(".lore/hook-sessions/{SID}.json")).exists());
    let outside: Vec<String> = std::fs::read_dir(sb.repo())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !["lore", ".git", "notes.md"].contains(&n.as_str()))
        .collect();
    assert!(outside.is_empty(), "{outside:?}");
    assert!(!sb.lore_dir().join("config.yml").exists(), "no registration happened");
}

#[test]
fn session_start_prints_context_unless_told_not_to() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let out = sb.hook(
        "session-start",
        SID,
        json!({"source":"startup","model":"claude-opus-5-5"}),
    );
    let printed = stdout(&out);
    assert!(
        printed.contains("--- lore/GUARDRAILS.md ---") && printed.contains("be careful"),
        "{printed}"
    );
    assert!(
        printed.contains("**Focus:** shipping"),
        "a legacy CONTEXT.md header is the state:\n{printed}"
    );

    let payload = json!({"session_id":"other-session","cwd":sb.repo(),"source":"startup"}).to_string();
    let out = sb.run_stdin(&["hook", "session-start", "--no-context"], &payload, &[]);
    assert!(out.status.success() && out.stdout.is_empty(), "{}", text(&out));
    assert_eq!(sb.session_logs().len(), 2, "logged all the same");
}

#[test]
fn session_start_exports_the_actor_for_later_commands() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let env_file = sb.root.join("claude-env");
    let payload = json!({"session_id":SID,"cwd":sb.repo(),"source":"startup","model":"claude-fable-5-2"}).to_string();
    let out = sb.run_stdin(
        &["hook", "session-start", "--no-context"],
        &payload,
        &[("CLAUDE_ENV_FILE", env_file.to_str().unwrap())],
    );
    assert!(out.status.success(), "{}", text(&out));
    let env = std::fs::read_to_string(&env_file).unwrap();
    assert_eq!(
        env,
        format!("export LORE_ACTOR='joabeliot Claude (Fable)'\nexport LORE_SESSION='{SID}'\n")
    );

    // What Keel or FML then do inside that session lands in the session's file, as the agent.
    let out = sb
        .cmd(&["log", "add", "--kind", "tool", "fml run checkout.fml: 7/7 passed"])
        .env("LORE_ACTOR", "joabeliot Claude (Fable)")
        .env("LORE_SESSION", SID)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(sb.session_logs().len(), 1);
    let entries = sb.log_json(&[]);
    assert_eq!(entries[1]["text"], "fml run checkout.fml: 7/7 passed");
    assert_eq!(entries[1]["actor"], "joabeliot Claude (Fable)");
    assert_eq!(entries[1]["session"], SID);
}

#[test]
fn the_model_comes_from_the_transcript_when_session_start_was_missed() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let transcript = sb.root.join("t.jsonl");
    std::fs::write(
        &transcript,
        "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-sonnet-5-5\",\"content\":[]}}\n",
    )
    .unwrap();
    sb.hook(
        "user-prompt",
        SID,
        json!({"prompt":"hello","transcript_path":transcript}),
    );
    let entries = sb.log_json(&[]);
    assert_eq!(entries.len(), 2);
    assert!(entries[0]["text"]
        .as_str()
        .unwrap()
        .starts_with("session joined (first hook seen mid-session): model claude-sonnet-5-5"));
    assert_eq!(entries[0]["actor"], "joabeliot Claude (Sonnet)");
    assert_eq!(entries[1]["actor"], "joabeliot");
}

#[test]
fn a_resumed_session_keeps_its_file_and_follows_a_model_switch() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    sb.hook(
        "session-start",
        SID,
        json!({"source":"startup","model":"claude-fable-5-2"}),
    );
    sb.hook(
        "session-start",
        SID,
        json!({"source":"resume","model":"claude-opus-5-5"}),
    );
    sb.hook(
        "post-tool",
        SID,
        json!({"tool_name":"Bash","tool_input":{"command":"ls"},"tool_response":{"stdout":"","stderr":""}}),
    );
    assert_eq!(sb.session_logs().len(), 1);
    let entries = sb.log_json(&[]);
    assert!(entries[1]["text"]
        .as_str()
        .unwrap()
        .starts_with("session continued (resume): model claude-opus-5-5"));
    assert_eq!(entries[2]["actor"], "joabeliot Claude (Opus)");
}

#[test]
fn reads_are_logged_only_when_asked() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let payload = json!({"session_id":SID,"cwd":sb.repo(),"tool_name":"Grep","tool_input":{"pattern":"fn main"},"tool_response":{}}).to_string();
    sb.run_stdin(&["hook", "post-tool"], &payload, &[]);
    assert!(sb.session_logs().is_empty(), "a search alone starts no log");
    sb.run_stdin(&["hook", "post-tool"], &payload, &[("LORE_LOG_READS", "1")]);
    let entries = sb.log_json(&[]);
    assert_eq!(entries.last().unwrap()["text"], "grep fn main");
}

#[test]
fn a_hook_never_fails_and_never_blocks() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    // Garbage, nothing, an unknown event, a payload with the wrong types.
    for (event, input) in [
        ("post-tool", "not json at all"),
        ("user-prompt", ""),
        (
            "stop",
            "{\"session_id\": 12, \"cwd\": [], \"last_assistant_message\": {}}",
        ),
        ("made-up-event", "{}"),
        (
            "post-tool",
            "{\"tool_name\":\"Edit\",\"tool_input\":\"oops\",\"tool_response\":null}",
        ),
        ("session-end", "{\"session_id\":\"never-started\"}"),
    ] {
        let out = sb.run_stdin(&["hook", event], input, &[]);
        assert_eq!(out.status.code(), Some(0), "{event} {input:?}: {}", text(&out));
        assert!(out.stdout.is_empty(), "{event}: silent on stdout");
    }
    // An unwritable log: the error goes to stderr, the exit is still 0.
    let _ = std::fs::remove_dir_all(sb.lore_dir().join("log/sessions"));
    sb.write("lore/log/sessions", "a file where the directory should be");
    let out = sb.hook("user-prompt", SID, json!({"prompt":"hi"}));
    assert_eq!(out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("lore hook user-prompt"),
        "{}",
        text(&out)
    );

    // No lore/ anywhere: nothing at all.
    let elsewhere = sb.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let out = sb.hook("session-start", "s2", json!({"cwd": elsewhere, "source":"startup"}));
    assert!(
        out.status.success() && out.stdout.is_empty() && out.stderr.is_empty(),
        "{}",
        text(&out)
    );
    assert!(!sb.home().join(".lore/hook-sessions/s2.json").exists());
}

#[test]
fn a_hook_is_fast() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    sb.hook(
        "session-start",
        SID,
        json!({"source":"startup","model":"claude-fable-5-2"}),
    );
    let payload = json!({"tool_name":"Edit","tool_input":{"file_path":"/x/a.rs","old_string":"a","new_string":"b"},"tool_response":{}});
    sb.hook("post-tool", SID, payload.clone()); // warm the file cache
    let started = std::time::Instant::now();
    for _ in 0..10 {
        sb.hook("post-tool", SID, payload.clone());
    }
    let each = started.elapsed().as_millis() / 10;
    // The budget is ~50 ms for a release build; a debug build on a busy CI box gets slack.
    assert!(each < 400, "post-tool took {each} ms per call");
}

#[test]
fn two_sessions_on_the_same_day_never_share_a_file() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    sb.hook("user-prompt", "aaaaaaaa-1111", json!({"prompt":"one"}));
    sb.hook("user-prompt", "bbbbbbbb-2222", json!({"prompt":"two"}));
    let names: Vec<String> = sb
        .session_logs()
        .iter()
        .map(|f| f.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.iter().any(|n| n.ends_with("-aaaaaaaa.md")) && names.iter().any(|n| n.ends_with("-bbbbbbbb.md")));
    assert_eq!(sb.log_json(&["--session", "bbbb"]).len(), 2);
}

// ─── takeover ───────────────────────────────────────────────────────────────

#[test]
fn takeover_from_a_fresh_clone_says_where_the_session_left_off() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    run_session(&sb);
    // The machine dies here: no session-end. The lore was committed and pushed.
    sb.git(&["add", "-A"]);
    sb.git(&["commit", "-q", "-m", "work + lore"]);

    // The laptop: a clone, another machine name, another HOME (no ~/.lore state).
    let laptop = sb.root.join("laptop");
    let out = std::process::Command::new("git")
        .args(["clone", "-q", sb.repo().to_str().unwrap(), laptop.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out));
    let home2 = sb.root.join("home2");
    std::fs::create_dir_all(&home2).unwrap();
    let run = |args: &[&str]| {
        let mut c = sb.cmd(args);
        c.current_dir(&laptop).env("HOME", &home2).env("LORE_MACHINE", "laptop");
        c.output().unwrap()
    };

    let out = run(&["takeover", "--json"]);
    assert!(out.status.success(), "{}", text(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["session"]["actor"], "joabeliot Claude (Fable)");
    assert_eq!(v["session"]["model"], "claude-fable-5-2");
    assert_eq!(v["session"]["machine"], "testbox");
    assert_eq!(v["session"]["id"], SID);
    assert_eq!(v["here"]["same_machine"], false);
    assert_eq!(v["prompts"].as_array().unwrap().len(), 1);
    assert!(v["prompts"][0]["text"]
        .as_str()
        .unwrap()
        .starts_with("add the actor rule"));
    assert_eq!(v["prompts"][0]["actor"], "joabeliot");
    let since: Vec<&str> = v["since_last_prompt"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["text"].as_str().unwrap())
        .collect();
    assert_eq!(since.len(), 7, "{since:?}");
    assert_eq!(since[0], "edit src/actor.rs (+2 -1)");
    let files: Vec<&str> = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["src/actor.rs", "notes.md", "src/sub.rs"]);
    assert_eq!(v["files"][1]["here"], "committed here", "notes.md came with the clone");
    assert_eq!(
        v["files"][0]["here"], "not in this checkout",
        "src/actor.rs was never committed"
    );
    assert_eq!(v["git"]["branch"], "main");
    assert_eq!(v["git"]["recorded"]["unpushed"], serde_json::Value::Null);
    assert!(v["git"]["recorded"]["uncommitted"].as_u64().unwrap() > 0);
    assert_eq!(v["session_totals"]["commits"][0], "1a2b3c4");
    assert!(v["next"]["from_log"]["text"]
        .as_str()
        .unwrap()
        .contains("Next: wire the installer."));
    assert_eq!(v["next"]["from_state"]["text"], "wire the hooks");
    assert_eq!(v["turn_in_progress"], false);
    let warnings = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        warnings.contains("uncommitted file(s) existed only on testbox"),
        "{warnings}"
    );
    let commands: Vec<&str> = v["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert_eq!(
        &commands[..3],
        ["git fetch --all --prune", "git checkout main", "git pull --ff-only"]
    );

    let out = run(&["takeover"]);
    let human = stdout(&out);
    for want in [
        "# Takeover — laptop",
        "who      joabeliot Claude (Fable)",
        "machine  testbox (not this machine)",
        "## Last user prompts",
        "add the actor rule",
        "## What the agent did since the last prompt",
        "edit src/actor.rs (+2 -1)",
        "→ commit 1a2b3c4 on main: actor rule",
        "## Files changed in the session (3)",
        "## Is the work committed and pushed?",
        "## Next step",
        "Next: wire the installer.",
        "## To get the same state",
        "git checkout main",
    ] {
        assert!(human.contains(want), "missing {want:?}:\n{human}");
    }
    assert!(!human.contains("sk_live"), "still scrubbed");
}

#[test]
fn takeover_notices_a_session_that_died_mid_turn() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    sb.hook(
        "session-start",
        SID,
        json!({"source":"startup","model":"claude-fable-5-2"}),
    );
    sb.hook("user-prompt", SID, json!({"prompt":"refactor the gate"}));
    sb.hook(
        "post-tool",
        SID,
        json!({"tool_name":"Bash","tool_input":{"command":"cargo build"},"tool_response":{"stdout":"","stderr":""}}),
    );
    let v: serde_json::Value = serde_json::from_str(&stdout(&sb.lore(&["takeover", "--json"]))).unwrap();
    assert_eq!(v["turn_in_progress"], true);
    assert!(
        v["warnings"].to_string().contains("stopped mid-turn"),
        "{}",
        v["warnings"]
    );
    assert_eq!(v["here"]["same_machine"], true);
}

#[test]
fn takeover_lists_tickets_in_progress_and_picks_a_named_session() {
    let sb = Sandbox::new();
    sb.create_project("DEM");
    sb.git_as("joabeliot");
    sb.lore(&["ticket", "add", "--name", "the gate", "--status", "todo"]);
    sb.lore(&["ticket", "start", "DEM-1", "--agent", "claude"]);
    sb.hook("user-prompt", "aaaaaaaa-1111", json!({"prompt":"first session"}));
    sb.hook("user-prompt", "bbbbbbbb-2222", json!({"prompt":"second session"}));
    let human = stdout(&sb.lore(&["takeover"]));
    assert!(
        human.contains("second session") && !human.contains("first session"),
        "the newest by default:\n{human}"
    );
    assert!(human.contains("DEM-1") && human.contains("the gate"), "{human}");
    let human = stdout(&sb.lore(&["takeover", "--session", "aaaa"]));
    assert!(human.contains("first session"), "{human}");
    sb.lore_fails(&["takeover", "--session", "zzzz"]);
}

#[test]
fn takeover_without_any_session_log_still_answers() {
    let sb = Sandbox::unregistered();
    let out = sb.lore(&["takeover"]);
    assert!(
        stdout(&out).contains("no session log yet") && stdout(&out).contains("wire the hooks"),
        "{}",
        text(&out)
    );
}
