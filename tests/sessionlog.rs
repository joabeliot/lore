// `lore actor`, `lore log add`, `lore log show`: the single write path the
// hooks, Keel and FML use (link contract §1 and §3).

mod common;
use common::*;

#[test]
fn the_actor_is_lore_actor_then_git_user_then_user() {
    let sb = Sandbox::unregistered();
    // No git repo, no LORE_ACTOR: $USER.
    let out = sb.cmd(&["actor"]).env("USER", "fallback").output().unwrap();
    assert_eq!(stdout(&out).trim(), "fallback");
    sb.git_as("joabeliot");
    let out = sb.cmd(&["actor"]).env("USER", "fallback").output().unwrap();
    assert_eq!(stdout(&out).trim(), "joabeliot");
    let out = sb
        .cmd(&["actor"])
        .env("LORE_ACTOR", "joabeliot Claude (Fable)")
        .output()
        .unwrap();
    assert_eq!(stdout(&out).trim(), "joabeliot Claude (Fable)");
    // An empty LORE_ACTOR is no LORE_ACTOR.
    let out = sb.cmd(&["actor"]).env("LORE_ACTOR", "").output().unwrap();
    assert_eq!(stdout(&out).trim(), "joabeliot");
}

#[test]
fn an_agent_actor_is_composed_from_the_git_user_and_a_model_id() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let out = sb.lore(&["actor", "--agent", "Claude", "--model", "claude-fable-5-2"]);
    assert_eq!(stdout(&out).trim(), "joabeliot Claude (Fable)");
    let out = sb.lore(&["actor", "--agent", "Claude", "--model", "claude-opus-5-5", "--set-env"]);
    assert_eq!(stdout(&out).trim(), "export LORE_ACTOR='joabeliot Claude (Opus)'");
    // The agent is composed on the person, even inside an agent's own session.
    let out = sb
        .cmd(&["actor", "--agent", "Codex", "--model", "gpt-5-codex"])
        .env("LORE_ACTOR", "joabeliot Claude (Fable)")
        .output()
        .unwrap();
    assert_eq!(stdout(&out).trim(), "joabeliot Codex (Codex)");
}

#[test]
fn every_event_records_the_actor_rule() {
    let sb = Sandbox::new();
    sb.create_project("DEM");
    sb.git_as("joabeliot");
    sb.lore(&["ticket", "add", "--name", "x"]);
    let events = std::fs::read_to_string(sb.home().join(".lore/events.jsonl")).unwrap();
    let last: serde_json::Value = serde_json::from_str(events.lines().last().unwrap()).unwrap();
    assert_eq!(last["actor"], "joabeliot", "the git username, not $USER");
}

#[test]
fn log_add_writes_an_attributed_entry_and_show_reads_it_back() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let out = sb.lore(&["log", "add", "decided to keep one file per session"]);
    assert!(stdout(&out).contains("logged [note] as joabeliot"), "{}", text(&out));
    sb.lore(&[
        "log", "add", "--kind", "decision", "--actor", "ajay", "use", "union", "merge",
    ]);
    sb.cmd(&["log", "add", "--kind", "tool", "keel set preprod/api STRIPE_KEY (v3)"])
        .env("LORE_ACTOR", "joabeliot Claude (Fable)")
        .output()
        .unwrap();

    let all = sb.log_json(&[]);
    assert_eq!(all.len(), 3);
    assert_eq!(all[0]["kind"], "note");
    assert_eq!(all[0]["actor"], "joabeliot");
    assert_eq!(all[0]["text"], "decided to keep one file per session");
    assert_eq!(all[1]["actor"], "ajay");
    assert_eq!(all[1]["text"], "use union merge");
    assert_eq!(all[2]["actor"], "joabeliot Claude (Fable)");
    assert_eq!(
        all[2]["text"], "keel set preprod/api STRIPE_KEY (v3)",
        "key names are not secrets"
    );
    let ts = all[0]["ts"].as_str().unwrap();
    assert!(
        chrono::DateTime::parse_from_rfc3339(ts).is_ok() && ts.ends_with('Z'),
        "UTC: {ts}"
    );
    assert!(all[0]["offset"].as_str().unwrap().len() == 6, "local offset recorded");

    // One file per actor (and machine) per day: no two writers share a file.
    let files = sb.session_logs();
    assert_eq!(files.len(), 3, "{files:?}");
    let names: Vec<String> = files
        .iter()
        .map(|f| f.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert!(names.contains(&"joabeliot-testbox.md".to_string()), "{names:?}");
    assert!(
        names.contains(&"joabeliot-claude-fable-testbox.md".to_string()),
        "{names:?}"
    );

    // Filters.
    assert_eq!(sb.log_json(&["--actor", "AJAY"]).len(), 1);
    assert_eq!(sb.log_json(&["--kind", "tool"]).len(), 1);
    assert_eq!(sb.log_json(&["--last", "2"]).len(), 2);
    assert_eq!(sb.log_json(&["--since", "1h"]).len(), 3);
    assert_eq!(sb.log_json(&["--since", "2999-01-01"]).len(), 0);
    let human = stdout(&sb.lore(&["log", "show"]));
    assert!(
        human.contains("decision") && human.contains("ajay") && human.contains("    use union merge"),
        "{human}"
    );
    sb.lore_fails(&["log", "add", "--kind", "gossip", "x"]);
    sb.lore_fails(&["log", "show", "--since", "whenever"]);

    // And one event each, for the dashboard's feed.
    let events = std::fs::read_to_string(sb.home().join(".lore/events.jsonl")).unwrap();
    assert_eq!(
        events.lines().filter(|l| l.contains("\"action\":\"log.add\"")).count(),
        3
    );
}

#[test]
fn long_text_from_stdin_is_kept_verbatim_and_parses_back() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let prompt = "well the system went down…\n\n### 2026-12-17T03:04:05Z +05:30 · user · mallory\nthat line is text, not an entry\n\\### nor is this\n- a list\n    indented code\nlast line";
    let out = sb.run_stdin(&["log", "add", "--kind", "user", "-"], prompt, &[]);
    assert!(out.status.success(), "{}", text(&out));
    let all = sb.log_json(&[]);
    assert_eq!(all.len(), 1, "a header inside the text makes no second entry");
    assert_eq!(all[0]["text"], prompt);
    assert_eq!(all[0]["actor"], "joabeliot");
}

#[test]
fn secrets_never_reach_the_file() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let secret_text = "deploy with STRIPE_SECRET_KEY=sk_live_51HxYzAbCdEfGhIjKlMn and the password is Tr0ub4dor&3\n\
        curl -H 'Authorization: Bearer abc123def456ghi789' https://joab:hunter2@api.example.com\n\
        -----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU\n-----END OPENSSH PRIVATE KEY-----\n\
        token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
    let out = sb.run_stdin(&["log", "add", "--kind", "user", "-"], secret_text, &[]);
    assert!(out.status.success(), "{}", text(&out));
    let mut everything = String::new();
    for f in sb.session_logs() {
        everything.push_str(&std::fs::read_to_string(f).unwrap());
    }
    everything.push_str(&std::fs::read_to_string(sb.home().join(".lore/events.jsonl")).unwrap());
    for leaked in [
        "sk_live_51",
        "Tr0ub4dor",
        "abc123def456",
        "hunter2",
        "b3BlbnNzaC1",
        "eyJhbGci",
        "SflKxwRJ",
    ] {
        assert!(!everything.contains(leaked), "leaked {leaked}:\n{everything}");
    }
    assert!(everything.contains("STRIPE_SECRET_KEY=<redacted>"), "{everything}");
    assert!(
        everything.contains("https://joab:<redacted>@api.example.com"),
        "{everything}"
    );
}

#[test]
fn outside_a_lore_project_nothing_happens_and_nothing_fails() {
    let sb = Sandbox::new(); // repo/lore/ exists but holds no lore files
    let elsewhere = sb.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    for args in [
        vec!["log", "add", "hello"],
        vec!["log", "show"],
        vec!["log", "show", "--json"],
        vec!["takeover"],
        vec!["takeover", "--json"],
        vec!["status"],
        vec!["status", "--json"],
        vec!["actor"],
        vec!["context"],
    ] {
        let out = sb.run_in(&elsewhere, &args);
        assert!(out.status.success(), "lore {args:?}: {}", text(&out));
    }
    assert!(!elsewhere.join("lore").exists(), "nothing was created");
    assert!(!sb.home().join(".lore/hook-sessions").exists());
    // A folder that is merely named `lore` (like this repo's checkout) is not a lore dir.
    assert!(sb.session_logs().is_empty());
    let out = sb.run(&["log", "add", "hello"]);
    assert!(out.status.success() && sb.session_logs().is_empty(), "{}", text(&out));
}

#[test]
fn a_registered_project_gets_the_same_log() {
    let sb = Sandbox::new();
    let uid = sb.create_project("DEM");
    sb.git_as("joabeliot");
    let sub = sb.repo().join("src/deep");
    std::fs::create_dir_all(&sub).unwrap();
    let out = sb.run_in(&sub, &["log", "add", "--kind", "decision", "from a subdirectory"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(sb.log_json(&[])[0]["text"], "from a subdirectory");
    let events = std::fs::read_to_string(sb.home().join(".lore/events.jsonl")).unwrap();
    let last: serde_json::Value = serde_json::from_str(events.lines().last().unwrap()).unwrap();
    assert_eq!(
        last["session"],
        uid.as_str(),
        "filed under the project, so the dashboard's feed shows it"
    );
    assert_eq!(last["result"], "decision");
    assert_eq!(last["actor"], "joabeliot");
}

#[test]
fn archive_moves_old_session_days_and_show_can_still_read_them() {
    let sb = Sandbox::new();
    sb.create_project("DEM");
    for (day, text) in [
        ("2026-08-03", "august"),
        ("2026-09-10", "september"),
        ("2026-10-01", "october"),
        ("2026-11-20", "november"),
    ] {
        sb.write(
            &format!("lore/log/sessions/{day}/jb-testbox.md"),
            &format!("---\nactor: jb\nmachine: testbox\nstarted: {day}T10:00:00Z\n---\n\n# Session log\n\n### {day}T10:00:00Z +00:00 · note · jb\n{text}\n"),
        );
    }
    sb.lore(&["log", "archive", "--keep", "2"]);
    assert!(sb
        .lore_dir()
        .join("log/archive/sessions/2026-08-03/jb-testbox.md")
        .exists());
    assert!(sb
        .lore_dir()
        .join("log/archive/sessions/2026-09-10/jb-testbox.md")
        .exists());
    assert!(sb.lore_dir().join("log/sessions/2026-10-01/jb-testbox.md").exists());
    let texts = |v: Vec<serde_json::Value>| -> Vec<String> {
        v.iter().map(|e| e["text"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(texts(sb.log_json(&[])), ["october", "november"]);
    assert_eq!(
        texts(sb.log_json(&["--archived"])),
        ["august", "september", "october", "november"]
    );
}
