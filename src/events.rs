// Append-only event log (ADR 0001 D4).
//
// Every mutating command appends exactly one JSON line to
// ~/.lore/events.jsonl — success or failure — so the dashboard can show a
// live feed, staleness can be measured from real activity (LOR-14), and an
// interrupted conductor run can be reconstructed. Read-only commands append
// nothing.
//
// A command fills in what it knows (project, ticket, detail) on a per-thread
// draft as it runs; main.rs appends the line once, with the outcome, after
// the command returns. One `write` of one line with O_APPEND, so concurrent
// writers interleave whole lines, never pieces of them.

use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    /// UTC, RFC 3339.
    pub ts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    pub actor: String,
    /// e.g. `ticket.add`, `ticket.done`, `session.close`.
    pub action: String,
    /// `ok`, `error`, or a command-specific outcome (`refused`, `forced`…).
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Default)]
struct Draft {
    session: Option<String>,
    project: Option<String>,
    ticket: Option<String>,
    actor: Option<String>,
    detail: Option<String>,
    result: Option<String>,
}

thread_local! {
    static DRAFT: RefCell<Draft> = RefCell::new(Draft::default());
}

pub fn note_project(session: &str, project: &str) {
    DRAFT.with(|d| {
        let mut d = d.borrow_mut();
        d.session = Some(session.to_string());
        d.project = Some(project.to_string());
    });
}

pub fn note_ticket(id: &str) {
    DRAFT.with(|d| d.borrow_mut().ticket = Some(id.to_string()));
}

pub fn note_actor(actor: &str) {
    DRAFT.with(|d| d.borrow_mut().actor = Some(actor.to_string()));
}

pub fn note_detail(detail: impl Into<String>) {
    DRAFT.with(|d| d.borrow_mut().detail = Some(detail.into()));
}

/// Overrides the `ok` a successful command would record (e.g. `forced`).
pub fn note_result(result: &str) {
    DRAFT.with(|d| d.borrow_mut().result = Some(result.to_string()));
}

/// Who is acting: `LORE_ACTOR`, else the noted `--agent`, else `$USER`.
pub fn default_actor() -> String {
    std::env::var("LORE_ACTOR")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_else(|| "unknown".to_string())
}

pub fn events_path() -> PathBuf {
    PathBuf::from(format!(
        "{}/.lore/events.jsonl",
        std::env::var("HOME").unwrap_or_default()
    ))
}

/// Build the event for `action` from the draft and the command's outcome,
/// and append it. Clears the draft.
pub fn finish(action: &str, outcome: &anyhow::Result<()>) -> anyhow::Result<Event> {
    let d = DRAFT.with(|d| std::mem::take(&mut *d.borrow_mut()));
    let (result, detail) = match outcome {
        Ok(()) => (d.result.unwrap_or_else(|| "ok".into()), d.detail),
        Err(e) => (
            "error".to_string(),
            Some(match d.detail {
                Some(x) => format!("{x}: {e}"),
                None => e.to_string(),
            }),
        ),
    };
    let event = Event {
        ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        session: d.session,
        project: d.project,
        ticket: d.ticket,
        actor: std::env::var("LORE_ACTOR")
            .ok()
            .filter(|s| !s.is_empty())
            .or(d.actor)
            .unwrap_or_else(default_actor),
        action: action.to_string(),
        result,
        detail,
    };
    append(&event)?;
    Ok(event)
}

pub fn append(event: &Event) -> anyhow::Result<()> {
    let path = events_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    f.write_all(line.as_bytes())?;
    Ok(())
}

/// Every event in the log, oldest first. Unparseable lines are skipped.
pub fn read_all() -> Vec<Event> {
    std::fs::read_to_string(events_path())
        .map(|s| s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// `lore events`: the tail of the log, optionally for one project or ticket.
pub fn cmd_events(project: Option<&str>, ticket: Option<&str>, limit: usize, json: bool) -> anyhow::Result<()> {
    let session = match project {
        Some(p) => Some(crate::project::Project::resolve(Some(p))?.uid),
        None => None,
    };
    let events: Vec<Event> = read_all()
        .into_iter()
        .filter(|e| session.is_none() || e.session == session)
        .filter(|e| ticket.is_none() || e.ticket.as_deref() == ticket)
        .collect();
    let tail = &events[events.len().saturating_sub(limit)..];
    for e in tail {
        if json {
            println!("{}", serde_json::to_string(e)?);
        } else {
            println!(
                "{}  {:<15} {:<6} {:<10} {:<10} {}",
                e.ts,
                e.action,
                e.result,
                e.ticket.as_deref().unwrap_or("-"),
                e.actor,
                e.detail.as_deref().unwrap_or("").replace('\n', " ")
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_is_one_line_of_json_and_round_trips() {
        let e = Event {
            ts: "2026-10-17T00:00:00.000Z".into(),
            session: Some("abc".into()),
            project: None,
            ticket: Some("X-1".into()),
            actor: "claude".into(),
            action: "ticket.done".into(),
            result: "ok".into(),
            detail: Some("line one\nline two".into()),
        };
        let line = serde_json::to_string(&e).unwrap();
        assert!(!line.contains('\n'));
        assert!(!line.contains("\"project\""), "absent fields are omitted: {line}");
        assert_eq!(serde_json::from_str::<Event>(&line).unwrap(), e);
    }
}
