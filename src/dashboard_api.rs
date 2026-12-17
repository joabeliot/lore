// Dashboard API for the board, live feed, ticket detail, runs and alerts
// (ADR 0001 D7, LOR-6).
//
// Read-only except two controls: STOP (a project or everything) and
// approve-manual. The server binds 127.0.0.1 (F9) and every request must
// carry a localhost Host header (no DNS rebinding). Controls also need the
// per-process token embedded in the page, sent as X-Lore-Token: a custom
// header makes any cross-site request a CORS preflight, which this server
// never approves — so another website can't press STOP for you.

use crate::conductor;
use crate::contracts;
use crate::events::{self, Event};
use crate::gate;
use crate::models::*;
use crate::project::Project;
use serde_json::{json, Value};

/// Every registered project, once per lore dir.
pub fn projects() -> Vec<Project> {
    let sessions = load_all_sessions().unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Project> = sessions
        .values()
        .filter_map(|s| Project::from_session(s).ok())
        .filter(|p| seen.insert(p.lore_dir.clone()))
        .collect();
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

fn project(uid: &str) -> anyhow::Result<Project> {
    projects()
        .into_iter()
        .find(|p| p.uid == uid || (uid.len() >= 4 && p.uid.starts_with(uid)))
        .ok_or_else(|| anyhow::anyhow!("no project {uid}"))
}

fn tickets(p: &Project) -> Vec<Ticket> {
    load_ticket_file(&p.ticket_path, &p.shorthand)
        .map(|tf| tf.tickets)
        .unwrap_or_default()
}

const STATUSES: [&str; 6] = ["backlog", "todo", "inprogress", "review", "blocked", "done"];

pub fn api_projects() -> anyhow::Result<Value> {
    Ok(Value::Array(
        projects()
            .iter()
            .map(|p| {
                let ts = tickets(p);
                let counts: serde_json::Map<String, Value> = STATUSES
                    .iter()
                    .map(|s| {
                        (
                            s.to_string(),
                            json!(ts.iter().filter(|t| t.status.to_string() == *s).count()),
                        )
                    })
                    .collect();
                json!({
                    "uid": p.uid,
                    "name": p.name,
                    "description": p.description,
                    "root": p.root,
                    "counts": counts,
                    "total": ts.len(),
                    "stopped": conductor::stopped(&p.uid).is_some(),
                })
            })
            .collect(),
    ))
}

fn ticket_card(p: &Project, t: &Ticket, runs: &[conductor::RunState]) -> Value {
    let run = runs.iter().find(|r| r.ticket == t.id);
    let ready = matches!(t.status, TicketStatus::Inprogress | TicketStatus::Review)
        && gate::done_blockers(&p.root, &p.lore_dir, t).is_empty();
    json!({
        "id": t.id,
        "name": t.name,
        "status": t.status.to_string(),
        "priority": t.priority.to_string(),
        "assigned_to": t.assigned_to,
        "attempts": t.attempts,
        "max_attempts": t.max_attempts(),
        "manual_open": t.manual.iter().filter(|m| m.approved_by.is_none()).count(),
        "review": t.review.as_ref().map(|r| json!({"reviewer": r.reviewer, "verdict": r.verdict})),
        "gate_ready": ready,
        "run": run.map(|r| json!({"state": r.state, "attempt": r.attempt, "branch": r.branch})),
    })
}

pub fn api_board(uid: &str) -> anyhow::Result<Value> {
    let p = project(uid)?;
    let runs = conductor::load_runs(&p.uid);
    let ts = tickets(&p);
    let columns: serde_json::Map<String, Value> = STATUSES
        .iter()
        .map(|s| {
            let cards: Vec<Value> = ts
                .iter()
                .filter(|t| t.status.to_string() == *s)
                .map(|t| ticket_card(&p, t, &runs))
                .collect();
            (s.to_string(), Value::Array(cards))
        })
        .collect();
    Ok(json!({ "uid": p.uid, "name": p.name, "stopped": conductor::stopped(&p.uid).is_some(), "columns": columns }))
}

pub fn api_ticket(uid: &str, id: &str) -> anyhow::Result<Value> {
    let p = project(uid)?;
    let t = tickets(&p)
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| anyhow::anyhow!("no ticket {id}"))?;
    let run = conductor::load_runs(&p.uid).into_iter().find(|r| r.ticket == id);
    let root = run
        .as_ref()
        .map(|r| r.worktree.clone())
        .unwrap_or_else(|| p.root.clone());
    let open_work = matches!(
        t.status,
        TicketStatus::Inprogress | TicketStatus::Review | TicketStatus::Blocked
    );
    let blockers = if open_work {
        gate::done_blockers(&root, &p.lore_dir, &t)
    } else {
        Vec::new()
    };
    let evs: Vec<Event> = events::read_all()
        .into_iter()
        .filter(|e| e.session.as_deref() == Some(&p.uid) && e.ticket.as_deref() == Some(id))
        .collect();
    Ok(json!({
        "uid": p.uid,
        "project": p.name,
        "ticket": t,
        "records": gate::load_records(&p.lore_dir, id),
        "blockers": blockers,
        "events": evs,
        "run": run,
    }))
}

pub fn api_events(uid: Option<&str>, limit: usize) -> anyhow::Result<Value> {
    let session = match uid {
        Some(u) => Some(project(u)?.uid),
        None => None,
    };
    let mut evs: Vec<Event> = events::read_all()
        .into_iter()
        .filter(|e| session.is_none() || e.session == session)
        .collect();
    evs.reverse();
    evs.truncate(limit);
    Ok(serde_json::to_value(evs)?)
}

/// The detailed session log of one project (or of every registered one),
/// newest first: who said what, what the agent did. Read from the project's
/// own `lore/log/sessions/`, so sessions pulled from other machines show too.
pub fn api_log(uid: Option<&str>, limit: usize) -> anyhow::Result<Value> {
    let which: Vec<Project> = match uid {
        Some(u) => vec![project(u)?],
        None => projects(),
    };
    let mut entries: Vec<Value> = Vec::new();
    for p in &which {
        let lore = std::path::Path::new(&p.lore_dir);
        let files = crate::sessionlog::read_files(lore, false);
        for f in files {
            for e in f.entries {
                entries.push(json!({
                    "ts": e.ts,
                    "offset": e.offset,
                    "kind": e.kind,
                    "actor": e.actor,
                    "text": e.text,
                    "session": e.session,
                    "machine": f.meta.machine,
                    "model": f.meta.model,
                    "file": e.file,
                    "project": p.name,
                }));
            }
        }
    }
    entries.sort_by(|a, b| b["ts"].as_str().cmp(&a["ts"].as_str()));
    entries.truncate(limit);
    Ok(Value::Array(entries))
}

pub fn api_runs() -> anyhow::Result<Value> {
    let global_stop =
        std::path::Path::new(&format!("{}/.lore/STOP", std::env::var("HOME").unwrap_or_default())).exists();
    let per: Vec<Value> = projects()
        .iter()
        .map(|p| json!({"uid": p.uid, "name": p.name, "stopped": conductor::stopped(&p.uid).is_some(), "runs": conductor::load_runs(&p.uid)}))
        .collect();
    Ok(json!({ "global_stop": global_stop, "projects": per }))
}

pub fn api_contracts(uid: &str) -> anyhow::Result<Value> {
    let p = project(uid)?;
    let ts = tickets(&p);
    let v: Vec<Value> = contracts::load(&p.lore_dir)
        .iter()
        .map(|c| {
            json!({
                "doc": c.doc,
                "flows": c.flows.iter().map(|f| json!({"path": f, "exists": std::path::Path::new(&p.root).join(f).exists()})).collect::<Vec<_>>(),
                "tests": c.tests,
                "tickets": c.tickets.iter().map(|id| json!({"id": id, "status": ts.iter().find(|t| &t.id == id).map(|t| t.status.to_string()).unwrap_or_else(|| "missing".into())})).collect::<Vec<_>>(),
                "verified_at": c.verified_at,
            })
        })
        .collect();
    Ok(Value::Array(v))
}

/// Things a person should look at: STOPs, blocked/parked tickets, forced
/// closes and errors from the last day, tickets gone quiet.
pub fn api_alerts() -> anyhow::Result<Value> {
    let mut alerts: Vec<Value> = Vec::new();
    let home = std::env::var("HOME").unwrap_or_default();
    if std::path::Path::new(&format!("{home}/.lore/STOP")).exists() {
        alerts.push(json!({"level": "warn", "project": null, "ticket": null, "message": "global STOP is set: no conductor run will start"}));
    }
    let day_ago = chrono::Utc::now() - chrono::Duration::hours(24);
    let recent: Vec<Event> = events::read_all()
        .into_iter()
        .filter(|e| {
            chrono::DateTime::parse_from_rfc3339(&e.ts)
                .map(|t| t.to_utc() > day_ago)
                .unwrap_or(false)
        })
        .collect();
    for p in projects() {
        if conductor::stopped(&p.uid).is_some() {
            alerts.push(json!({"level": "warn", "project": p.name, "uid": p.uid, "ticket": null, "message": "STOP is set for this project"}));
        }
        for t in tickets(&p).iter().filter(|t| t.status == TicketStatus::Blocked) {
            let why = t
                .logs
                .iter()
                .rev()
                .find(|l| matches!(l.event.as_str(), "blocked" | "parked"))
                .and_then(|l| l.detail.clone())
                .unwrap_or_else(|| "blocked".into());
            alerts.push(json!({"level": "action", "project": p.name, "uid": p.uid, "ticket": t.id, "manual_open": t.manual.iter().any(|m| m.approved_by.is_none()), "message": why}));
        }
        if let Ok(f) = crate::doctor::ticket_drift(&p, 3) {
            for x in f {
                alerts.push(
                    json!({"level": "info", "project": p.name, "uid": p.uid, "ticket": x.at, "message": x.message}),
                );
            }
        }
        for e in recent.iter().filter(|e| e.session.as_deref() == Some(&p.uid)) {
            match e.result.as_str() {
                "forced" => alerts.push(json!({"level": "warn", "project": p.name, "uid": p.uid, "ticket": e.ticket, "ts": e.ts, "message": format!("{} FORCED past the gate by {}: {}", e.action, e.actor, e.detail.clone().unwrap_or_default())})),
                "error" | "timeout" => alerts.push(json!({"level": "info", "project": p.name, "uid": p.uid, "ticket": e.ticket, "ts": e.ts, "message": format!("{} failed: {}", e.action, e.detail.clone().unwrap_or_default())})),
                _ => {}
            }
        }
    }
    Ok(Value::Array(alerts))
}

// ─── controls ───────────────────────────────────────────────────────────────

fn control_event(p: Option<&Project>, ticket: Option<&str>, action: &str, actor: &str, result: &str, detail: String) {
    let _ = events::append(&Event {
        ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        session: p.map(|p| p.uid.clone()),
        project: p.map(|p| p.name.clone()),
        ticket: ticket.map(str::to_string),
        actor: actor.to_string(),
        action: action.to_string(),
        result: result.to_string(),
        detail: Some(detail),
    });
}

pub fn post_stop(body: &Value) -> anyhow::Result<Value> {
    let clear = body["clear"].as_bool().unwrap_or(false);
    let p = match body["session"].as_str() {
        Some(uid) => Some(project(uid)?),
        None if body["all"].as_bool() == Some(true) => None,
        None => anyhow::bail!("say which: {{\"session\": uid}} or {{\"all\": true}}"),
    };
    let target = conductor::set_stop(p.as_ref().map(|p| p.uid.as_str()), clear)?;
    control_event(
        p.as_ref(),
        None,
        "conductor.stop",
        "dashboard",
        if clear { "cleared" } else { "set" },
        target.display().to_string(),
    );
    Ok(json!({"stopped": !clear, "file": target}))
}

pub fn post_approve(body: &Value) -> anyhow::Result<Value> {
    let uid = body["session"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing session"))?;
    let id = body["ticket"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing ticket"))?;
    let by = body["by"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow::anyhow!("missing by (who is approving)"))?;
    let p = project(uid)?;
    let a = conductor::approve(&p, id, by)?;
    control_event(
        Some(&p),
        Some(id),
        "conductor.approve",
        &format!("{by} (dashboard)"),
        if a.done { "ok" } else { "pending" },
        format!("{} item(s); done: {}", a.approved, a.done),
    );
    Ok(serde_json::to_value(a)?)
}

// ─── request guards ────────────────────────────────────────────────────────

/// Only `localhost:<port>` / `127.0.0.1:<port>` may talk to us (DNS rebinding).
pub fn host_ok(host: Option<&str>, port: u16) -> bool {
    let Some(h) = host else { return false };
    let h = h.trim().to_lowercase();
    [format!("127.0.0.1:{port}"), format!("localhost:{port}")].contains(&h)
        || (port == 80 && (h == "127.0.0.1" || h == "localhost"))
}

pub fn query(url: &str) -> std::collections::HashMap<String, String> {
    url.split_once('?')
        .map(|(_, q)| {
            q.split('&')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.to_string(), percent_decode(v)))
                .collect()
        })
        .unwrap_or_default()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert!(host_ok(Some("127.0.0.1:8080"), 8080));
        assert!(host_ok(Some("localhost:8080"), 8080));
        assert!(!host_ok(Some("evil.example:8080"), 8080));
        assert!(!host_ok(Some("127.0.0.1:9999"), 8080));
        assert!(!host_ok(None, 8080));
    }

    #[test]
    fn queries() {
        let q = query("/api/ticket?session=abc&id=FML-2&x=a%20b+c");
        assert_eq!(q["session"], "abc");
        assert_eq!(q["id"], "FML-2");
        assert_eq!(q["x"], "a b c");
    }
}
