// Lore as the hub (link contract §2 and §3): `lore status`, the Tools section
// of `lore context`, and Keel's and FML's findings in `lore doctor` — against
// fake `keel` / `fml` executables on a temp PATH.

mod common;
use common::*;
use std::os::unix::fs::PermissionsExt;
use std::process::Output;

/// Put an executable shell script named `name` on the sandbox's fake PATH.
fn fake(sb: &Sandbox, name: &str, script: &str) {
    let bin = sb.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let path = bin.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // macOS checks a new executable on its first run, which can take longer
    // than the test's timeout; get that over with here.
    if !script.contains("sleep") {
        let _ = std::process::Command::new(&path)
            .args(["status", "--json"])
            .env("LORE_LOG", "0")
            .output();
    }
}

/// Run lore with the fake tools visible (and only them, plus the system).
fn with_tools(sb: &Sandbox, args: &[&str]) -> Output {
    let bin = sb.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let mut c = sb.cmd(args);
    c.env_remove("LORE_NO_TOOLS")
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin", bin.display()),
        )
        .env("LORE_TOOL_TIMEOUT_MS", "3000");
    c.output().unwrap()
}

const KEEL_BAD: &str = r#"[ "$1 $2" = "status --json" ] || exit 2
echo '{"tool":"keel","version":"0.3.0","ok":false,"summary":"preprod: 3 rules fail","items":[{"level":"error","id":"preprod-rules","text":"STRIPE_KEY must be set in preprod"},{"level":"warn","id":"staging-unfilled","text":"2 values unfilled in staging"},{"level":"info","id":"envs","text":"2 envs"}]}'
exit 1"#;
const FML_OK: &str = r#"echo '{"tool":"fml","version":"0.2.0","ok":true,"summary":"4 flows, graph fresh","items":[]}'"#;

fn project() -> Sandbox {
    let sb = Sandbox::new();
    sb.create_project("DEM");
    sb.write("lore/STATE.md", "# State\n\n**Focus:** x\n**Next:** y\n");
    sb.git_as("joabeliot");
    sb
}

#[test]
fn context_gets_a_tools_section_with_one_line_per_installed_tool() {
    let sb = project();
    fake(&sb, "keel", KEEL_BAD);
    fake(&sb, "fml", FML_OK);
    let out = with_tools(&sb, &["context"]);
    assert!(out.status.success(), "{}", text(&out));
    let s = stdout(&out);
    assert!(s.contains("--- Tools ---"), "{s}");
    assert!(
        s.contains("keel 0.3.0: NOT OK — preprod: 3 rules fail [1 error(s), 1 warning(s): `keel status`]"),
        "{s}"
    );
    assert!(s.contains("fml 0.2.0: ok — 4 flows, graph fresh"), "{s}");
}

#[test]
fn absent_tools_are_silence() {
    let sb = project();
    let out = with_tools(&sb, &["context"]);
    assert!(
        out.status.success() && !stdout(&out).contains("Tools"),
        "{}",
        text(&out)
    );
    fake(&sb, "fml", FML_OK);
    let s = stdout(&with_tools(&sb, &["context"]));
    assert!(
        s.contains("fml 0.2.0: ok") && !s.contains("keel"),
        "only the tool that exists:\n{s}"
    );
    let out = with_tools(&sb, &["doctor", "tools", "--strict"]);
    assert!(out.status.success(), "a healthy tool is no finding: {}", text(&out));
}

#[test]
fn a_slow_tool_is_one_line_and_costs_only_the_timeout() {
    let sb = project();
    fake(&sb, "keel", "sleep 30");
    fake(&sb, "fml", FML_OK);
    let started = std::time::Instant::now();
    let out = with_tools(&sb, &["context"]);
    assert!(started.elapsed().as_secs() < 10, "took {:?}", started.elapsed());
    let s = stdout(&out);
    assert!(
        out.status.success() && s.contains("keel: status timed out after 3s"),
        "{s}"
    );
    assert!(s.contains("fml 0.2.0: ok"), "the other tool still answers:\n{s}");
}

#[test]
fn garbage_and_crashes_are_one_line_never_fatal() {
    let sb = project();
    fake(&sb, "keel", "echo 'Segmentation fault <html>not json</html>'; exit 139");
    fake(&sb, "fml", "echo '{\"unrelated\": true}'");
    let out = with_tools(&sb, &["context"]);
    let s = stdout(&out);
    assert!(out.status.success(), "{}", text(&out));
    assert!(s.contains("keel: status exited 139 without the shared JSON"), "{s}");
    assert!(
        s.contains("fml: status printed something that is not the shared JSON"),
        "{s}"
    );
    assert!(s.contains("--- lore/STATE.md ---"), "the rest of the context is intact");
}

#[test]
fn doctor_includes_the_other_tools_errors_and_warnings() {
    let sb = project();
    fake(&sb, "keel", KEEL_BAD);
    fake(&sb, "fml", FML_OK);
    let out = with_tools(&sb, &["doctor", "tools"]);
    let s = stdout(&out);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        s.contains("keel: preprod-rules  [error] STRIPE_KEY must be set in preprod"),
        "{s}"
    );
    assert!(
        s.contains("keel: staging-unfilled  [warn] 2 values unfilled in staging"),
        "{s}"
    );
    assert!(!s.contains("2 envs"), "info items are not findings:\n{s}");
    assert!(!s.contains("fml"), "{s}");
    let json: serde_json::Value =
        serde_json::from_str(&stdout(&with_tools(&sb, &["doctor", "tools", "--json"]))).unwrap();
    assert_eq!(json[0]["area"], "tools");
    assert_eq!(json[0]["at"], "keel: preprod-rules");
    assert!(!with_tools(&sb, &["doctor", "tools", "--strict"]).status.success());
    // The other tool is told not to log its status check back into lore.
    fake(
        &sb,
        "keel",
        "[ \"$LORE_LOG\" = 0 ] && echo '{\"tool\":\"keel\",\"ok\":true,\"summary\":\"quiet\"}'",
    );
    assert!(stdout(&with_tools(&sb, &["context"])).contains("keel: ok — quiet"));
}

#[test]
fn the_hook_prints_the_tools_section_too() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    fake(&sb, "fml", FML_OK);
    let bin = sb.root.join("bin");
    let payload = serde_json::json!({"session_id":"s1","cwd":sb.repo(),"source":"startup"}).to_string();
    let mut c = sb.cmd(&["hook", "session-start"]);
    c.env_remove("LORE_NO_TOOLS")
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
    use std::io::Write;
    let mut child = c
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(payload.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        stdout(&out).contains("fml 0.2.0: ok — 4 flows, graph fresh"),
        "{}",
        text(&out)
    );
}

// ─── lore status ────────────────────────────────────────────────────────────

fn status(sb: &Sandbox) -> (Output, serde_json::Value) {
    let out = sb.run(&["status", "--json"]);
    let v = serde_json::from_str(&stdout(&out)).unwrap_or_else(|e| panic!("{e}: {}", text(&out)));
    (out, v)
}

fn item<'a>(v: &'a serde_json::Value, id: &str) -> Option<&'a serde_json::Value> {
    v["items"].as_array().unwrap().iter().find(|i| i["id"] == id)
}

#[test]
fn status_has_the_shared_shape() {
    let sb = project();
    sb.lore(&["ticket", "add", "--name", "a", "--status", "todo"]);
    sb.lore(&["ticket", "start", "DEM-1", "--agent", "claude"]);
    let (out, v) = status(&sb);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(stdout(&out).trim().lines().count(), 1, "one line of JSON");
    assert_eq!(v["tool"], "lore");
    assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["ok"], true);
    assert!(
        v["summary"].as_str().unwrap().starts_with("demo: 1 in progress"),
        "{}",
        v["summary"]
    );
    assert_eq!(item(&v, "tickets-inprogress").unwrap()["text"], "in progress: DEM-1");
    assert_eq!(item(&v, "tickets-inprogress").unwrap()["level"], "info");
    assert!(item(&v, "state-age").is_some(), "{v}");
    for i in v["items"].as_array().unwrap() {
        assert!(matches!(i["level"].as_str(), Some("error" | "warn" | "info")), "{i}");
        assert!(i["id"].is_string() && i["text"].is_string());
    }
    let human = stdout(&sb.lore(&["status"]));
    assert!(
        human.starts_with(&format!(
            "lore {} — ok — demo: 1 in progress",
            env!("CARGO_PKG_VERSION")
        )),
        "{human}"
    );
    assert!(
        human.contains("tickets-inprogress") && human.contains("DEM-1"),
        "{human}"
    );
}

#[test]
fn status_reports_lore_that_exists_only_here() {
    let sb = project();
    // A remote to be ahead of.
    let remote = sb.root.join("remote.git");
    std::process::Command::new("git")
        .args(["init", "-q", "--bare", remote.to_str().unwrap()])
        .output()
        .unwrap();
    sb.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    sb.git(&["push", "-q", "-u", "origin", "main"]);
    let (_, v) = status(&sb);
    assert!(
        item(&v, "lore-unpushed").is_none() && item(&v, "lore-uncommitted").is_none(),
        "{v}"
    );

    sb.lore(&["log", "add", "a note nobody else has"]);
    let (out, v) = status(&sb);
    assert_eq!(item(&v, "lore-uncommitted").unwrap()["level"], "warn", "{v}");
    assert_eq!(out.status.code(), Some(0), "warnings are still ok");
    assert!(
        item(&v, "last-session").unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("joabeliot"),
        "{v}"
    );

    sb.git(&["add", "-A"]);
    sb.git(&["commit", "-q", "-m", "lore"]);
    let (_, v) = status(&sb);
    assert!(item(&v, "lore-uncommitted").is_none(), "{v}");
    assert!(
        item(&v, "lore-unpushed").unwrap()["text"]
            .as_str()
            .unwrap()
            .starts_with("1 commit(s) touching lore/"),
        "{v}"
    );
}

#[test]
fn status_is_not_ok_and_exits_one_on_a_broken_ticket_file() {
    let sb = project();
    sb.write("lore/workspace/ticket.json", "{ this is not json");
    let (out, v) = status(&sb);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(v["ok"], false);
    assert_eq!(item(&v, "tickets-unreadable").unwrap()["level"], "error");
    assert_eq!(
        sb.run(&["status", "--frobnicate"]).status.code(),
        Some(2),
        "usage errors exit 2"
    );
}

#[test]
fn status_works_in_an_unregistered_repo_and_the_version_flag_is_plain() {
    let sb = Sandbox::unregistered();
    sb.git_as("joabeliot");
    let (out, v) = status(&sb);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(v["ok"], true);
    assert!(
        item(&v, "state-age").unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("lore/CONTEXT.md"),
        "{v}"
    );
    assert_eq!(
        stdout(&sb.lore(&["--version"])).trim(),
        format!("lore {}", env!("CARGO_PKG_VERSION"))
    );
}
