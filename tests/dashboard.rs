// LOR-6 / ADR D7: dashboard endpoints, controls, and the request guards.
//
// The server runs as a child process on a free loopback port with
// --no-open, so no browser is launched.

mod common;

use common::Sandbox;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

struct Server {
    child: std::process::Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(sb: &Sandbox) -> Server {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = sb
        .cmd(&["dashboard", "--port", &port.to_string(), "--no-open"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // Owned by Server from here, so Drop kills and reaps it on every path.
    let server = Server { child, port };
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return server;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("dashboard didn't start");
}

/// A raw HTTP/1.0 request; returns (status, body).
fn http(port: u16, method: &str, path: &str, host: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.0\r\nHost: {host}\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let status = out.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = out
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body)
}

fn get(port: u16, path: &str) -> serde_json::Value {
    let (status, body) = http(port, "GET", path, &format!("127.0.0.1:{port}"), &[], "");
    assert_eq!(status, 200, "{path}: {body}");
    serde_json::from_str(&body).unwrap_or_else(|e| panic!("{path} isn't JSON ({e}): {body}"))
}

fn token(port: u16) -> String {
    let (_, html) = http(port, "GET", "/", &format!("localhost:{port}"), &[], "");
    let i = html.find("name=\"lore-token\" content=\"").unwrap() + "name=\"lore-token\" content=\"".len();
    html[i..i + 32].to_string()
}

fn project() -> (Sandbox, String) {
    let sb = Sandbox::new();
    let uid = sb.create_project("W");
    sb.lore(&["ticket", "add", "--name", "plain"]);
    sb.lore(&[
        "ticket",
        "add",
        "--name",
        "needs a person",
        "--manual",
        "copy reads well",
        "--verify",
        "ok: true",
    ]);
    sb.git_init();
    sb.lore(&["ticket", "start", "W-2", "--agent", "agy"]);
    sb.lore(&["inspect", "W-2"]);
    sb.lore(&["ticket", "review", "W-2", "--reviewer", "codex", "--approve"]);
    (sb, uid)
}

#[test]
fn read_endpoints_return_json() {
    let (sb, uid) = project();
    let s = serve(&sb);
    let projects = get(s.port, "/api/v2/projects");
    assert_eq!(projects[0]["name"], "demo");
    assert_eq!(projects[0]["counts"]["review"], 1);
    let board = get(s.port, &format!("/api/board?session={uid}"));
    assert_eq!(board["columns"]["backlog"][0]["id"], "W-1");
    assert_eq!(board["columns"]["review"][0]["manual_open"], 1);
    let detail = get(s.port, &format!("/api/ticket?session={}&id=W-2", &uid[..8]));
    assert_eq!(detail["ticket"]["id"], "W-2");
    assert_eq!(detail["records"][0]["ok"], true);
    assert!(
        detail["blockers"].to_string().contains("manual"),
        "{}",
        detail["blockers"]
    );
    let events = get(s.port, "/api/events?limit=3");
    assert_eq!(events.as_array().unwrap().len(), 3);
    assert_eq!(events[0]["action"], "ticket.review", "newest first");
    assert!(get(s.port, "/api/runs")["projects"].is_array());
    assert!(get(s.port, &format!("/api/contracts?session={uid}")).is_array());
    let alerts = get(s.port, "/api/alerts");
    assert!(alerts.is_array());
    // The old endpoints still answer.
    assert!(get(s.port, "/api/projects").is_array() || get(s.port, "/api/projects").is_object());
}

#[test]
fn a_foreign_host_is_refused() {
    let (sb, _) = project();
    let s = serve(&sb);
    let (status, _) = http(s.port, "GET", "/api/v2/projects", "evil.example", &[], "");
    assert_eq!(status, 403, "DNS-rebinding guard");
}

#[test]
fn controls_need_the_page_token() {
    let (sb, uid) = project();
    let s = serve(&sb);
    let host = format!("127.0.0.1:{}", s.port);
    let body = format!(r#"{{"session":"{uid}"}}"#);
    let (status, _) = http(
        s.port,
        "POST",
        "/api/stop",
        &host,
        &[("Content-Type", "application/json")],
        &body,
    );
    assert_eq!(status, 403, "no token");
    let (status, _) = http(s.port, "POST", "/api/stop", &host, &[("X-Lore-Token", "guess")], &body);
    assert_eq!(status, 403, "wrong token");
    let stop = sb.home().join(format!(".lore/runs/{uid}/STOP"));
    assert!(!stop.exists());

    let t = token(s.port);
    let (status, out) = http(s.port, "POST", "/api/stop", &host, &[("X-Lore-Token", &t)], &body);
    assert_eq!(status, 200, "{out}");
    assert!(stop.exists());
    assert_eq!(get(s.port, "/api/v2/projects")[0]["stopped"], true);
    let (status, _) = http(
        s.port,
        "POST",
        "/api/stop",
        &host,
        &[("X-Lore-Token", &t)],
        &format!(r#"{{"session":"{uid}","clear":true}}"#),
    );
    assert_eq!(status, 200);
    assert!(!stop.exists());
}

#[test]
fn approve_from_the_dashboard_finishes_the_ticket() {
    let (sb, uid) = project();
    let s = serve(&sb);
    let t = token(s.port);
    let host = format!("127.0.0.1:{}", s.port);
    let (status, out) = http(
        s.port,
        "POST",
        "/api/approve",
        &host,
        &[("X-Lore-Token", &t)],
        &format!(r#"{{"session":"{uid}","ticket":"W-2"}}"#),
    );
    assert_eq!(status, 400, "who approves is required: {out}");
    let (status, out) = http(
        s.port,
        "POST",
        "/api/approve",
        &host,
        &[("X-Lore-Token", &t)],
        &format!(r#"{{"session":"{uid}","ticket":"W-2","by":"jb"}}"#),
    );
    assert_eq!(status, 200, "{out}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["done"], true, "{out}");
    assert_eq!(sb.status("W-2"), "done");
    let log = std::fs::read_to_string(sb.home().join(".lore/events.jsonl")).unwrap();
    assert!(log.contains("\"actor\":\"jb (dashboard)\""), "the approval is an event");
}

#[test]
fn the_page_carries_the_token_and_no_external_requests() {
    let (sb, _) = project();
    let s = serve(&sb);
    let (status, html) = http(s.port, "GET", "/", &format!("localhost:{}", s.port), &[], "");
    assert_eq!(status, 200);
    assert!(!html.contains("__LORE_TOKEN__"));
    assert!(
        !html.contains("https://"),
        "the dashboard works offline and calls nothing outside"
    );
}

#[test]
fn the_session_log_and_its_actors_reach_the_dashboard() {
    let (sb, uid) = project();
    sb.git_as("joabeliot");
    sb.hook(
        "session-start",
        "s-1",
        serde_json::json!({"source":"startup","model":"claude-fable-5-2"}),
    );
    sb.hook("user-prompt", "s-1", serde_json::json!({"prompt":"ship the dashboard"}));
    sb.hook(
        "post-tool",
        "s-1",
        serde_json::json!({"tool_name":"Bash","tool_input":{"command":"cargo build"},"tool_response":{"stdout":"","stderr":""}}),
    );
    let server = serve(&sb);
    // The pushed log, newest first, with who and on which machine.
    let log = get(server.port, &format!("/api/log?session={uid}"));
    let log = log.as_array().unwrap();
    assert_eq!(log.len(), 3, "{log:?}");
    assert_eq!(log[0]["text"], "$ cargo build");
    assert_eq!(log[0]["actor"], "joabeliot Claude (Fable)");
    assert_eq!(log[0]["machine"], "testbox");
    assert_eq!(log[1]["kind"], "user");
    assert_eq!(log[1]["actor"], "joabeliot");
    assert_eq!(
        get(server.port, "/api/log").as_array().unwrap().len(),
        3,
        "every project"
    );
    // And the live feed carries the same entries as events, attributed.
    let feed = get(server.port, &format!("/api/events?session={uid}"));
    let adds: Vec<&serde_json::Value> = feed
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "log.add")
        .collect();
    assert_eq!(adds.len(), 3, "{feed}");
    assert_eq!(adds[0]["actor"], "joabeliot Claude (Fable)");
    assert_eq!(adds[0]["detail"], "$ cargo build");
    assert_eq!(adds[1]["result"], "user");
    let (_, html) = http(server.port, "GET", "/", &format!("localhost:{}", server.port), &[], "");
    assert!(
        html.contains("data-view=\"log\"") && html.contains("renderLog"),
        "the tab is there"
    );
}
