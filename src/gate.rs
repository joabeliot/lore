// Ticket gates (ADR 0001 D1, D2; findings F2, F3).
//
// Every status change goes through `check_transition`. `done` additionally
// needs `done_blockers` to come back empty:
//   - a green inspect record (LOR-4 writes them) taken at the current HEAD,
//     with no uncommitted changes outside lore/;
//   - protected files unchanged since the ticket's baseline;
//   - every red_then_green verify step seen failing before it passed;
//   - every manual item approved;
//   - an `approve` review by someone other than the ticket's assignee, at
//     the current HEAD.
// `--force --reason` exists (GUARDRAILS allows it only if logged loudly): it
// records a `forced` event and a ticket log naming every skipped blocker.
//
// No model opinions in here: everything is a file, a hash or an exit code.

use crate::models::{Expect, Ticket, TicketStatus, Verdict};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

// ─── Transitions ────────────────────────────────────────────────────────────

/// The legal moves. `done` is reachable only through `lore ticket done`, which
/// also runs the gate; `done → inprogress` reopens.
pub fn allowed(from: &TicketStatus, to: &TicketStatus) -> bool {
    use TicketStatus::*;
    if from == to {
        return *to != Done; // re-start (reassign) is fine; re-done is not
    }
    matches!(
        (from, to),
        (Backlog, Todo | Inprogress | Blocked)
            | (Todo, Backlog | Inprogress | Blocked)
            | (Inprogress, Todo | Review | Blocked | Done)
            | (Review, Inprogress | Blocked | Done)
            | (Blocked, Backlog | Todo | Inprogress)
            | (Done, Inprogress)
    )
}

pub fn check_transition(id: &str, from: &TicketStatus, to: &TicketStatus) -> anyhow::Result<()> {
    if allowed(from, to) {
        return Ok(());
    }
    let hint = match (from, to) {
        (_, TicketStatus::Done) if *from == TicketStatus::Done => "it is already done".to_string(),
        (TicketStatus::Backlog | TicketStatus::Todo, TicketStatus::Done) => {
            "start it first (lore ticket start), then build, inspect and review it".to_string()
        }
        (TicketStatus::Blocked, TicketStatus::Done | TicketStatus::Review) => {
            "unblock it first (back to inprogress)".to_string()
        }
        _ => format!("{} can go to: {}", from, targets(from).join(", ")),
    };
    anyhow::bail!("{}: {} → {} isn't allowed — {}", id, from, to, hint)
}

fn targets(from: &TicketStatus) -> Vec<String> {
    use TicketStatus::*;
    [Backlog, Todo, Inprogress, Review, Done, Blocked]
        .iter()
        .filter(|t| *t != from && allowed(from, t))
        .map(|t| t.to_string())
        .collect()
}

// ─── Inspect records (written by `lore inspect`, LOR-4) ────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InspectRecord {
    /// 1, 2, 3… per ticket.
    pub n: u32,
    pub ticket: String,
    pub at: String,
    /// `git rev-parse HEAD`, or "none" outside git.
    pub head: String,
    /// Uncommitted files outside lore/ when it ran. Non-empty = not a basis for done.
    #[serde(default)]
    pub dirty: Vec<String>,
    #[serde(default)]
    pub protect_hash: String,
    pub ok: bool,
    pub checks: Vec<CheckRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CheckRecord {
    pub name: String,
    /// context | workdir | git | build | verify
    pub kind: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub duration_ms: u64,
    /// Last lines of output, or why it failed.
    #[serde(default)]
    pub tail: String,
}

pub fn records_dir(lore_dir: &str, ticket: &str) -> std::path::PathBuf {
    Path::new(lore_dir).join("workspace/inspect").join(ticket)
}

/// Every record for a ticket, oldest first.
pub fn load_records(lore_dir: &str, ticket: &str) -> Vec<InspectRecord> {
    let mut out: Vec<InspectRecord> = std::fs::read_dir(records_dir(lore_dir, ticket))
        .map(|d| {
            d.filter_map(|e| e.ok())
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .filter_map(|s| serde_json::from_str(&s).ok())
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|r: &InspectRecord| r.n);
    out
}

// ─── Repository facts ───────────────────────────────────────────────────────

fn git(root: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn current_head(root: &str) -> String {
    git(root, &["rev-parse", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| "none".to_string())
}

/// Uncommitted paths, ignoring lore/ itself — ticket and log updates are
/// expected to be pending while a ticket is being closed.
#[allow(dead_code)] // inspect records it (LOR-4)
pub fn dirty_files(root: &str) -> Vec<String> {
    git(root, &["status", "--porcelain", "--untracked-files=all"])
        .map(|s| {
            s.lines()
                .filter_map(|l| l.get(3..))
                .map(|p| p.trim_matches('"').to_string())
                .map(|p| p.rsplit(" -> ").next().unwrap_or(&p).to_string())
                .filter(|p| !p.starts_with("lore/"))
                .collect()
        })
        .unwrap_or_default()
}

/// Files under `root`, relative — git's view when it's a repo (tracked plus
/// untracked-but-not-ignored, so node_modules and build output are skipped).
fn project_files(root: &str) -> Vec<String> {
    if let Some(s) = git(root, &["ls-files", "-co", "--exclude-standard"]) {
        return s.lines().map(|l| l.to_string()).collect();
    }
    let mut out = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(root)];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name == ".git" || name == "target" || name == "node_modules" {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().to_string());
            }
        }
    }
    out
}

/// `*` (within a segment), `**` (any depth), `?`. Anchored, relative to the root.
pub fn glob_to_regex(glob: &str) -> regex::Regex {
    let mut re = String::from("^");
    let mut chars = glob.trim_start_matches("./").chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
                if chars.peek() == Some(&'/') {
                    chars.next();
                    re.push_str("(?:.*/)?");
                } else {
                    re.push_str(".*");
                }
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
    }
    // A bare directory protects everything under it.
    re.push_str("(?:/.*)?$");
    regex::Regex::new(&re).expect("escaped glob is a valid regex")
}

pub fn protected_files(root: &str, globs: &[String]) -> Vec<String> {
    if globs.is_empty() {
        return Vec::new();
    }
    let res: Vec<regex::Regex> = globs.iter().map(|g| glob_to_regex(g)).collect();
    let mut files: Vec<String> = project_files(root)
        .into_iter()
        .filter(|f| res.iter().any(|r| r.is_match(f)))
        .collect();
    files.sort();
    files
}

/// sha256 over each protected file's path and content. "" when nothing is protected.
pub fn protect_hash(root: &str, globs: &[String]) -> String {
    if globs.is_empty() {
        return String::new();
    }
    let mut h = Sha256::new();
    for f in protected_files(root, globs) {
        h.update(f.as_bytes());
        h.update([0]);
        h.update(Sha256::digest(
            std::fs::read(Path::new(root).join(&f)).unwrap_or_default(),
        ));
    }
    format!("{:x}", h.finalize())
}

// ─── The done gate ──────────────────────────────────────────────────────────

/// Everything standing between this ticket and `done`. Empty means it may close.
pub fn done_blockers(root: &str, lore_dir: &str, t: &Ticket) -> Vec<String> {
    let mut b = Vec::new();
    let head = current_head(root);
    let records = load_records(lore_dir, &t.id);

    match records.last() {
        None => b.push(format!("no inspect record — run `lore inspect {}`", t.id)),
        Some(r) => {
            if !r.ok {
                let failed: Vec<&str> = r.checks.iter().filter(|c| !c.ok).map(|c| c.name.as_str()).collect();
                b.push(format!("the latest inspect (#{}) failed: {}", r.n, failed.join(", ")));
            }
            if r.head != head {
                b.push(format!(
                    "the latest inspect (#{}) was at {}, HEAD is now {} — inspect again",
                    r.n,
                    short(&r.head),
                    short(&head)
                ));
            }
            if !r.dirty.is_empty() {
                b.push(format!(
                    "the latest inspect (#{}) ran with uncommitted changes ({}) — commit, then inspect again",
                    r.n,
                    r.dirty.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            for step in t.verify.iter().filter(|s| s.expect == Expect::RedThenGreen) {
                let seen_red = records[..records.len() - 1].iter().any(|old| {
                    old.checks
                        .iter()
                        .any(|c| c.kind == "verify" && c.name == step.name && !c.ok)
                });
                if !seen_red {
                    b.push(format!("verify '{}' must be seen failing before it passes (red_then_green); no earlier inspect saw it red", step.name));
                }
            }
        }
    }

    if !t.protect.is_empty() {
        let now = protect_hash(root, &t.protect);
        match t.protect_baseline.as_deref() {
            None => b.push("protected files have no baseline — `lore ticket start` records one".to_string()),
            Some(base) if base != now => b.push(format!(
                "protected files changed since the baseline ({})",
                t.protect.join(", ")
            )),
            Some(_) => {
                if let Some(r) = records.last() {
                    if r.protect_hash != now {
                        b.push("protected files differ from what the latest inspect saw".to_string());
                    }
                }
            }
        }
    }

    let open: Vec<&str> = t
        .manual
        .iter()
        .filter(|m| m.approved_by.is_none())
        .map(|m| m.text.as_str())
        .collect();
    if !open.is_empty() {
        b.push(format!(
            "{} manual item(s) not approved: {}",
            open.len(),
            open.join("; ")
        ));
    }

    match &t.review {
        None => b.push(format!(
            "no review — `lore ticket review {} --reviewer <name> --approve`",
            t.id
        )),
        Some(r) => {
            if r.verdict != Verdict::Approve {
                b.push(format!("the latest review by {} asked for changes", r.reviewer));
            } else if r.head != head {
                b.push(format!(
                    "the review by {} was at {}, HEAD is now {} — review again",
                    r.reviewer,
                    short(&r.head),
                    short(&head)
                ));
            }
            if is_author(t, &r.reviewer) {
                b.push(format!(
                    "{} is the ticket's assignee and can't review their own work",
                    r.reviewer
                ));
            }
        }
    }
    b
}

pub fn is_author(t: &Ticket, who: &str) -> bool {
    t.assigned_to
        .as_deref()
        .is_some_and(|a| a.eq_ignore_ascii_case(who.trim()))
}

fn short(head: &str) -> &str {
    head.get(..8).unwrap_or(head)
}

#[cfg(test)]
mod tests {
    use super::*;
    use TicketStatus::*;

    #[test]
    fn the_transition_table() {
        let legal = [
            (Backlog, Todo),
            (Backlog, Inprogress),
            (Todo, Inprogress),
            (Inprogress, Review),
            (Inprogress, Done),
            (Review, Done),
            (Review, Inprogress),
            (Inprogress, Blocked),
            (Blocked, Inprogress),
            (Done, Inprogress),
            (Inprogress, Inprogress),
        ];
        for (f, t) in &legal {
            assert!(allowed(f, t), "{f} → {t} should be legal");
        }
        let illegal = [
            (Backlog, Done),
            (Todo, Done),
            (Blocked, Done),
            (Done, Done),
            (Backlog, Review),
            (Done, Todo),
            (Blocked, Review),
        ];
        for (f, t) in &illegal {
            assert!(!allowed(f, t), "{f} → {t} should be refused");
            assert!(check_transition("X-1", f, t).is_err());
        }
    }

    #[test]
    fn statuses_round_trip() {
        for s in ["backlog", "todo", "inprogress", "review", "done", "blocked"] {
            let st: TicketStatus = s.parse().unwrap();
            assert_eq!(st.to_string(), s);
            assert_eq!(serde_json::to_string(&st).unwrap(), format!("\"{s}\""));
        }
        assert!("finished".parse::<TicketStatus>().is_err());
    }

    #[test]
    fn globs() {
        let m = |g: &str, p: &str| glob_to_regex(g).is_match(p);
        assert!(m("tests/**", "tests/a/b.rs"));
        assert!(m("tests/*.rs", "tests/a.rs"));
        assert!(!m("tests/*.rs", "tests/a/b.rs"));
        assert!(m("**/*_test.dart", "test/x/y_test.dart"));
        assert!(m("**/*_test.dart", "y_test.dart"));
        assert!(m("tests", "tests/anything.rs"), "a bare dir protects its contents");
        assert!(!m("tests", "tests2/x"));
        assert!(m("a?c.txt", "abc.txt"));
        assert!(!m("a.c", "abc"), "dots are literal");
    }

    #[test]
    fn an_old_ticket_json_still_loads() {
        let old = r#"{"id":"X-1","name":"t","status":"inprogress","priority":"P1"}"#;
        let t: Ticket = serde_json::from_str(old).unwrap();
        assert!(t.verify.is_empty() && t.manual.is_empty() && t.review.is_none());
        assert_eq!(t.max_attempts(), 2);
        // …and saving it adds no gate fields it doesn't have.
        let back = serde_json::to_string(&t).unwrap();
        assert!(!back.contains("verify") && !back.contains("review"), "{back}");
    }

    #[test]
    fn reviewer_is_not_the_author() {
        let mut t: Ticket =
            serde_json::from_str(r#"{"id":"X-1","name":"t","status":"inprogress","priority":"P1"}"#).unwrap();
        t.assigned_to = Some("agy".into());
        assert!(is_author(&t, "AGY"));
        assert!(!is_author(&t, "codex"));
    }
}
