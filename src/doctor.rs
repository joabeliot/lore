// `lore doctor` — lore that lies, found before it misleads someone.
//
//   docs     (LOR-15) backticked files, `lore` commands and routes that the
//            project no longer has
//   tickets  (LOR-14) work that went quiet, and work that looks finished but
//            was never closed
//   state    (LOR-17) STATE.md older than the log it summarises; log months
//            that could be archived
//   linked   (LOR-7) code-linked docs whose `paths` changed since `verified_at`
//   tools    (link contract §3) Keel's and FML's own error/warn items, when
//            those tools are installed
//
// Read-only and deterministic. Exit 0 unless `--strict` and something was
// found, so it can sit in CI or a pre-commit hook once a project is clean.
//
// `writeback_gaps` (LOR-16) is the end-of-slice check `ticket done` prints:
// which of STATE/log, the test registry and the ticket's own context docs
// weren't touched while the ticket was open.

use crate::gate;
use crate::models::{load_ticket_file, Ticket, TicketStatus};
use crate::profile::split_context;
use crate::project::Project;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub area: &'static str,
    /// Where: a lore file (with line) or a ticket id.
    pub at: String,
    pub message: String,
}

pub fn cmd_doctor(areas: &[String], stale_days: i64, strict: bool, json: bool, all: bool) -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    let want = |a: &str| areas.is_empty() || areas.iter().any(|x| x == a);
    let mut findings = Vec::new();
    if want("docs") {
        findings.extend(docs_drift(&p, all));
    }
    if want("tickets") {
        findings.extend(ticket_drift(&p, stale_days)?);
    }
    if want("state") {
        findings.extend(state_drift(&p));
    }
    if want("linked") {
        findings.extend(linked_drift(&p));
    }
    if want("tools") {
        findings.extend(tool_findings(&p));
    }
    if json {
        let v: Vec<serde_json::Value> = findings
            .iter()
            .map(|f| serde_json::json!({"area": f.area, "at": f.at, "message": f.message}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else if findings.is_empty() {
        println!("🩺 {}: nothing found", p.name);
    } else {
        println!("🩺 {}: {} finding(s)", p.name, findings.len());
        let mut area = "";
        for f in &findings {
            if f.area != area {
                area = f.area;
                println!("\n{area}:");
            }
            println!("  {}  {}", f.at, f.message);
        }
    }
    if strict && !findings.is_empty() {
        anyhow::bail!("{} finding(s)", findings.len());
    }
    Ok(())
}

/// Everything doctor finds in lore itself (not the other tools), with the
/// defaults — what `lore status` counts.
pub fn own_findings(p: &Project) -> Vec<Finding> {
    let mut f = docs_drift(p, false);
    f.extend(ticket_drift(p, 3).unwrap_or_default());
    f.extend(state_drift(p));
    f.extend(linked_drift(p));
    f
}

/// Keel's and FML's error and warn items, prefixed with the tool (contract §3).
pub fn tool_findings(p: &Project) -> Vec<Finding> {
    crate::tools::tool_findings(Path::new(&p.root))
        .into_iter()
        .map(|(tool, id, level, text)| Finding {
            area: "tools",
            at: format!("{tool}: {id}"),
            message: format!("[{level}] {text}"),
        })
        .collect()
}

// ─── docs (LOR-15) ──────────────────────────────────────────────────────────

/// Lore docs worth checking: files that claim to describe the project *now*.
/// The log (and a legacy CONTEXT.md's log) records what was true; ideas/ and
/// decisions/ talk about other repos and planned work; human-only files and
/// raw captures aren't ours to judge. `all` checks everything but the log.
fn lore_docs(lore: &Path, all: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![lore.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                let history = matches!(name.as_str(), "workspace" | "sessions" | "log" | "local" | "archive");
                let elsewhere = matches!(name.as_str(), "ideas" | "decisions" | "bullpen" | "skills");
                if !history && (all || !elsewhere) {
                    stack.push(path);
                }
            } else if name.ends_with(".md") && !matches!(name.as_str(), "OG.md" | "MISSION.md" | "CHANGELOG.md") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// Words on a line that say "this doesn't exist yet, on purpose".
pub const NOT_A_CLAIM: &[&str] = &["not written yet", "if present", "(planned"];

const CODE_EXTS: &[&str] = &[
    "rs", "md", "ts", "tsx", "js", "jsx", "mjs", "json", "yml", "yaml", "toml", "dart", "py", "go", "sh", "html",
    "css", "sql", "fml", "rml", "swift", "kt", "java", "rb", "lock", "txt",
];

#[derive(Debug, PartialEq)]
enum Token {
    File(String),
    Command(Vec<String>),
    Route(String),
}

/// What a backticked span refers to, if it's something we can check.
fn classify(span: &str) -> Option<Token> {
    let s = span.trim();
    if s.is_empty()
        || s.contains("://")
        || s.contains(['*', '<', '>', '[', ']', '{', '}', '$', '|'])
        || s.contains("YYYY")
        || s.contains("NNNN")
    {
        return None;
    }
    if let Some(rest) = s.strip_prefix("lore ") {
        return Some(Token::Command(
            rest.split_whitespace()
                .take_while(|w| !w.starts_with('-'))
                .map(String::from)
                .collect(),
        ));
    }
    if s.contains(' ') {
        return None;
    }
    if s.starts_with("/api/") {
        // `/api/ticket?session=&id=`: the route is the path.
        return Some(Token::Route(s.split('?').next().unwrap_or(s).to_string()));
    }
    if s.starts_with('/') || s.starts_with('~') {
        return None; // machine paths: not this project's files
    }
    let ext = Path::new(s.trim_end_matches('/'))
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    let looks_like_file =
        ext.as_deref().is_some_and(|e| CODE_EXTS.contains(&e)) || (s.contains('/') && s.ends_with('/'));
    looks_like_file.then(|| Token::File(s.trim_start_matches("./").to_string()))
}

fn backticked(line: &str) -> Vec<&str> {
    // Odd segments between backticks, only when the span is closed.
    let parts: Vec<&str> = line.split('`').collect();
    (1..parts.len().saturating_sub(1))
        .step_by(2)
        .map(|i| parts[i])
        .collect()
}

/// The `lore` CLI's command paths, e.g. ["ticket", "done"].
fn known_commands() -> HashSet<Vec<String>> {
    let mut out = HashSet::new();
    fn walk(cmd: &clap::Command, prefix: Vec<String>, out: &mut HashSet<Vec<String>>) {
        for sub in cmd.get_subcommands() {
            let mut path = prefix.clone();
            path.push(sub.get_name().to_string());
            out.insert(path.clone());
            walk(sub, path, out);
        }
    }
    walk(&crate::cli_command(), Vec::new(), &mut out);
    out
}

pub fn docs_drift(p: &Project, all: bool) -> Vec<Finding> {
    let root = Path::new(&p.root);
    let lore = Path::new(&p.lore_dir);
    let files: Vec<String> = gate::project_files(&p.root);
    let file_set: HashSet<&str> = files.iter().map(|s| s.as_str()).collect();
    let basenames: HashSet<String> = files
        .iter()
        .filter_map(|f| Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();
    let dirs: HashSet<String> = files
        .iter()
        .flat_map(|f| {
            let mut v = Vec::new();
            let mut cur = Path::new(f).parent();
            while let Some(d) = cur.filter(|d| !d.as_os_str().is_empty()) {
                v.push(d.to_string_lossy().to_string());
                cur = d.parent();
            }
            v
        })
        .collect();
    let commands = known_commands();
    let mut code_text: Option<String> = None;

    let mut out = Vec::new();
    for doc in lore_docs(lore, all) {
        let Ok(text) = std::fs::read_to_string(&doc) else {
            continue;
        };
        // A legacy CONTEXT.md: only its header is current state.
        let text = if doc.file_name().is_some_and(|n| n == "CONTEXT.md") {
            split_context(&text).0
        } else {
            text
        };
        let rel_doc = doc.strip_prefix(root).unwrap_or(&doc).to_string_lossy().to_string();
        let mut in_fence = false;
        for (i, line) in text.lines().enumerate() {
            if line.trim_start().starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            // A reference that's meant to be missing for now says so.
            let lower = line.to_lowercase();
            if in_fence || NOT_A_CLAIM.iter().any(|m| lower.contains(m)) {
                continue;
            }
            for span in backticked(line) {
                let at = format!("{}:{}", rel_doc, i + 1);
                match classify(span) {
                    Some(Token::File(f)) => {
                        let bare = f.trim_end_matches('/');
                        let candidates = [
                            bare.to_string(),
                            format!("lore/{bare}"),
                            doc.parent()
                                .and_then(|d| d.strip_prefix(root).ok())
                                .map(|d| d.join(bare).to_string_lossy().to_string())
                                .unwrap_or_default(),
                        ];
                        let exists = candidates.iter().any(|c| {
                            !c.is_empty()
                                && (file_set.contains(c.as_str()) || dirs.contains(c) || root.join(c).exists())
                        }) || (!bare.contains('/') && basenames.contains(bare));
                        if !exists {
                            out.push(Finding {
                                area: "docs",
                                at,
                                message: format!("`{f}` doesn't exist"),
                            });
                        }
                    }
                    Some(Token::Command(words)) if !words.is_empty() => {
                        // `lore <cmd>` must exist; a command with subcommands
                        // needs a real one (`lore ticket done`, not `lore ticket finish`).
                        let top = commands.contains(&words[..1]);
                        let has_subs = commands.iter().any(|c| c.len() == 2 && c[0] == words[0]);
                        let ok = top && (!has_subs || words.len() < 2 || commands.contains(&words[..2]));
                        if !ok {
                            out.push(Finding {
                                area: "docs",
                                at,
                                message: format!(
                                    "`lore {}` isn't a lore command",
                                    words[..words.len().min(2)].join(" ")
                                ),
                            });
                        }
                    }
                    Some(Token::Route(r)) => {
                        let code = code_text.get_or_insert_with(|| {
                            files
                                .iter()
                                .filter(|f| !f.starts_with("lore/") && !f.ends_with(".md"))
                                .filter_map(|f| std::fs::read_to_string(root.join(f)).ok())
                                .collect::<Vec<_>>()
                                .join("\n")
                        });
                        if !code.contains(&r) {
                            out.push(Finding {
                                area: "docs",
                                at,
                                message: format!("route `{r}` appears nowhere in the code"),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

// ─── linked (LOR-7: staleness of code-linked docs) ─────────────────────────

#[derive(Debug, Default, serde::Deserialize)]
struct Linked {
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    verified_at: Option<serde_yaml::Value>,
}

/// Code-linked lore files whose code changed after they were last checked:
/// `git log <verified_at>..HEAD -- <paths>` isn't empty.
pub fn linked_drift(p: &Project) -> Vec<Finding> {
    let mut out = Vec::new();
    for doc in lore_docs(Path::new(&p.lore_dir), true) {
        let Ok(text) = std::fs::read_to_string(&doc) else {
            continue;
        };
        let Some(rest) = text.strip_prefix("---\n") else {
            continue;
        };
        let Some(end) = rest.find("\n---") else { continue };
        let Ok(fm) = serde_yaml::from_str::<Linked>(&rest[..end]) else {
            continue;
        };
        if fm.paths.is_empty() {
            continue;
        }
        let at = doc.strip_prefix(&p.root).unwrap_or(&doc).to_string_lossy().to_string();
        let verified = match &fm.verified_at {
            Some(serde_yaml::Value::String(s)) => s.trim().to_string(),
            Some(v) => serde_yaml::to_string(v).unwrap_or_default().trim().to_string(),
            None => String::new(),
        };
        if verified.is_empty() || verified == "unverified" {
            out.push(Finding {
                area: "linked",
                at,
                message: "never verified against the code (verified_at missing or `unverified`)".into(),
            });
            continue;
        }
        let ok_commit = std::process::Command::new("git")
            .args(["rev-parse", "--verify", "--quiet", &format!("{verified}^{{commit}}")])
            .current_dir(&p.root)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if !ok_commit {
            out.push(Finding {
                area: "linked",
                at,
                message: format!("verified_at `{verified}` isn't a commit in this repo"),
            });
            continue;
        }
        let mut args = vec![
            "log".to_string(),
            "--format=%h".into(),
            format!("{verified}..HEAD"),
            "--".into(),
        ];
        args.extend(fm.paths.iter().map(|g| format!(":(glob){g}")));
        let changed = std::process::Command::new("git")
            .args(&args)
            .current_dir(&p.root)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).lines().count())
            .unwrap_or(0);
        if changed > 0 {
            out.push(Finding {
                area: "linked",
                at,
                message: format!("{changed} commit(s) touched {} since verified_at {verified} — re-check the doc, then bump verified_at", fm.paths.join(", ")),
            });
        }
    }
    out
}

// ─── tickets (LOR-14) ───────────────────────────────────────────────────────

/// The last time anything happened to a ticket: its own logs, or the event log.
fn last_activity(t: &Ticket, events: &[crate::events::Event]) -> Option<chrono::DateTime<chrono::Utc>> {
    let from_logs = t
        .logs
        .iter()
        .filter_map(|l| chrono::DateTime::parse_from_rfc3339(&l.at).ok())
        .map(|d| d.to_utc())
        .max();
    let from_events = events
        .iter()
        .filter(|e| e.ticket.as_deref() == Some(&t.id))
        .filter_map(|e| chrono::DateTime::parse_from_rfc3339(&e.ts).ok())
        .map(|d| d.to_utc())
        .max();
    from_logs.max(from_events)
}

pub fn ticket_drift(p: &Project, stale_days: i64) -> anyhow::Result<Vec<Finding>> {
    let tf = load_ticket_file(&p.ticket_path, &p.shorthand)?;
    let events: Vec<crate::events::Event> = crate::events::read_all()
        .into_iter()
        .filter(|e| e.session.as_deref() == Some(&p.uid))
        .collect();
    let now = chrono::Utc::now();
    let mut out = Vec::new();
    for t in &tf.tickets {
        if !matches!(t.status, TicketStatus::Inprogress | TicketStatus::Review) {
            continue;
        }
        // Looks finished: the gate would pass right now.
        if gate::done_blockers(&p.root, &p.lore_dir, t).is_empty() {
            out.push(Finding {
                area: "tickets",
                at: t.id.clone(),
                message: format!(
                    "passes the done gate but is still {} — close it: lore ticket done {}",
                    t.status, t.id
                ),
            });
            continue;
        }
        match last_activity(t, &events) {
            Some(when) if (now - when).num_days() >= stale_days => out.push(Finding {
                area: "tickets",
                at: t.id.clone(),
                message: format!(
                    "{} with no activity for {} days (assigned: {}) — finished and not closed, or abandoned?",
                    t.status,
                    (now - when).num_days(),
                    t.assigned_to.as_deref().unwrap_or("-")
                ),
            }),
            None => out.push(Finding {
                area: "tickets",
                at: t.id.clone(),
                message: format!("{} with no recorded activity at all", t.status),
            }),
            _ => {}
        }
    }
    Ok(out)
}

// ─── state + log (LOR-17) ───────────────────────────────────────────────────

pub fn state_drift(p: &Project) -> Vec<Finding> {
    let lore = Path::new(&p.lore_dir);
    let mut out = Vec::new();
    let state = lore.join("STATE.md");
    if !state.exists() {
        if lore.join("CONTEXT.md").exists() {
            out.push(Finding {
                area: "state",
                at: "lore/CONTEXT.md".into(),
                message: "legacy layout: `lore migrate --profile backend|frontend` splits it into STATE.md + log/"
                    .into(),
            });
        }
        return out;
    }
    // The newest log entry is later than STATE.md's last change: the state
    // probably wasn't rewritten at the end of that session.
    let state_changed = file_date(&p.root, &state);
    let newest_entry = latest_log_date(lore);
    if let (Some(s), Some(l)) = (state_changed, newest_entry) {
        if l > s {
            out.push(Finding {
                area: "state",
                at: "lore/STATE.md".into(),
                message: format!("last changed {s}, but the log has an entry from {l} — rewrite Focus/Phase/Open/Next"),
            });
        }
    }
    let months = log_months(lore);
    if months.len() > ARCHIVE_KEEP + 1 {
        out.push(Finding {
            area: "state",
            at: "lore/log/".into(),
            message: format!(
                "{} month files; `lore log archive` moves all but the latest {} to log/archive/",
                months.len(),
                ARCHIVE_KEEP
            ),
        });
    }
    out
}

/// When a file last changed: its last commit if it's committed and clean, else its mtime.
fn file_date(root: &str, path: &Path) -> Option<chrono::NaiveDate> {
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().to_string();
    let dirty = std::process::Command::new("git")
        .args(["status", "--porcelain", "--", &rel])
        .current_dir(root)
        .output()
        .map(|o| !o.stdout.is_empty())
        .unwrap_or(true);
    if !dirty {
        if let Ok(o) = std::process::Command::new("git")
            .args(["log", "-1", "--format=%cs", "--", &rel])
            .current_dir(root)
            .output()
        {
            if let Ok(d) = chrono::NaiveDate::parse_from_str(String::from_utf8_lossy(&o.stdout).trim(), "%Y-%m-%d") {
                return Some(d);
            }
        }
    }
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(chrono::DateTime::<chrono::Local>::from(modified).date_naive())
}

fn log_months(lore: &Path) -> Vec<PathBuf> {
    let mut m: Vec<PathBuf> = std::fs::read_dir(lore.join("log"))
        .map(|d| {
            d.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md"))
                .collect()
        })
        .unwrap_or_default();
    m.sort();
    m
}

fn latest_log_date(lore: &Path) -> Option<chrono::NaiveDate> {
    log_months(lore)
        .iter()
        .flat_map(|m| split_context(&std::fs::read_to_string(m).unwrap_or_default()).1)
        .filter_map(|e| chrono::NaiveDate::parse_from_str(&e.date, "%Y-%m-%d").ok())
        .max()
}

/// Months kept in log/ by `lore log archive`; older ones move to log/archive/.
pub const ARCHIVE_KEEP: usize = 3;

pub fn cmd_log_archive(keep: usize) -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    let lore = Path::new(&p.lore_dir);
    let months = log_months(lore);
    let mut moved = Vec::new();
    if months.len() > keep {
        let archive = lore.join("log/archive");
        std::fs::create_dir_all(&archive)?;
        for m in &months[..months.len() - keep] {
            let dest = archive.join(m.file_name().unwrap());
            if dest.exists() {
                anyhow::bail!("{} already exists; not overwriting", dest.display());
            }
            std::fs::rename(m, &dest)?;
            moved.push(m.file_name().unwrap().to_string_lossy().to_string());
        }
    }
    // Session-log days follow the same rule: the latest `keep` months stay.
    let days = crate::sessionlog::archive_sessions(lore, keep)?;
    if moved.is_empty() && days.is_empty() {
        println!(
            "{} month file(s) in log/; nothing older than the latest {} to archive",
            months.len(),
            keep
        );
        return Ok(());
    }
    let mut detail = Vec::new();
    if !moved.is_empty() {
        println!(
            "Moved {} to lore/log/archive/ (kept the latest {})",
            moved.join(", "),
            keep
        );
        detail.push(moved.join(", "));
    }
    if !days.is_empty() {
        println!(
            "Moved {} session-log day(s) to lore/log/archive/sessions/ ({} … {})",
            days.len(),
            days.first().unwrap(),
            days.last().unwrap()
        );
        detail.push(format!("{} session day(s)", days.len()));
    }
    crate::events::note_detail(format!("archived {}", detail.join("; ")));
    Ok(())
}

// ─── write-back (LOR-16) ───────────────────────────────────────────────────

/// Lore files that should usually change while a ticket is worked on, and
/// weren't. Soft: printed by `ticket done`, never blocks it.
pub fn writeback_gaps(p: &Project, t: &Ticket) -> Vec<String> {
    let Some(since) = t
        .logs
        .iter()
        .find(|l| l.event == "started")
        .map(|l| l.at.clone())
        .or_else(|| t.started_at.clone())
    else {
        return Vec::new();
    };
    let changed = match &t.started_head {
        Some(head) => changed_since_commit(&p.root, head),
        None => changed_since(&p.root, &since),
    };
    let touched = |rel: &str| changed.iter().any(|c| c == rel || c.starts_with(&format!("{rel}/")));
    let lore_rel = Path::new(&p.lore_dir)
        .strip_prefix(&p.root)
        .map(|r| r.to_string_lossy().to_string())
        .unwrap_or_else(|_| "lore".into());
    let mut gaps = Vec::new();
    let has_state = Path::new(&p.lore_dir).join("STATE.md").exists();
    if has_state {
        if !touched(&format!("{lore_rel}/STATE.md")) {
            gaps.push("STATE.md (Focus/Phase/Open/Next)".to_string());
        }
        if !touched(&format!("{lore_rel}/log")) {
            gaps.push("a log/ entry".to_string());
        }
    } else if !touched(&format!("{lore_rel}/CONTEXT.md")) {
        gaps.push("CONTEXT.md (header + log entry)".to_string());
    }
    let code_changed = changed.iter().any(|c| !c.starts_with(&format!("{lore_rel}/")));
    if code_changed
        && Path::new(&p.lore_dir).join("testing/registry.md").exists()
        && !touched(&format!("{lore_rel}/testing/registry.md"))
    {
        gaps.push("testing/registry.md".to_string());
    }
    for ctx in &t.context {
        if ctx.starts_with("features/") && !touched(&format!("{lore_rel}/{ctx}")) {
            gaps.push(ctx.clone());
        }
    }
    gaps
}

/// Paths changed since commit `head`, plus anything uncommitted now.
fn changed_since_commit(root: &str, head: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(o) = std::process::Command::new("git")
        .args(["diff", "--name-only", head, "HEAD"])
        .current_dir(root)
        .output()
    {
        out.extend(
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.is_empty())
                .map(String::from),
        );
    }
    out.extend(uncommitted(root));
    out.sort();
    out.dedup();
    out
}

fn uncommitted(root: &str) -> Vec<String> {
    std::process::Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(root)
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.get(3..))
                .map(|p| p.trim_matches('"').to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// Paths changed since `since` (RFC 3339 or a date): commits after it, plus
/// anything uncommitted now. For tickets started before `started_head` existed.
fn changed_since(root: &str, since: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(o) = std::process::Command::new("git")
        .args(["log", &format!("--since={since}"), "--name-only", "--format="])
        .current_dir(root)
        .output()
    {
        out.extend(
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.is_empty())
                .map(String::from),
        );
    }
    if let Ok(o) = std::process::Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(root)
        .output()
    {
        out.extend(
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter_map(|l| l.get(3..))
                .map(|p| p.trim_matches('"').to_string()),
        );
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_counts_as_a_reference() {
        assert_eq!(classify("src/main.rs"), Some(Token::File("src/main.rs".into())));
        assert_eq!(classify("main.rs"), Some(Token::File("main.rs".into())));
        assert_eq!(classify("lore/features/"), Some(Token::File("lore/features/".into())));
        assert_eq!(
            classify("lore ticket done FML-3"),
            Some(Token::Command(vec!["ticket".into(), "done".into(), "FML-3".into()]))
        );
        assert_eq!(
            classify("lore inspect --json"),
            Some(Token::Command(vec!["inspect".into()]))
        );
        assert_eq!(classify("/api/overview"), Some(Token::Route("/api/overview".into())));
        assert_eq!(
            classify("/api/ticket?session=&id="),
            Some(Token::Route("/api/ticket".into()))
        );
        for skip in [
            "features/<area>/<flow>.md",
            "log/YYYY-MM.md",
            "tests/**",
            "https://x.io/a.md",
            "~/.lore/events.jsonl",
            "/Users/x/y.rs",
            "cargo test",
            "Ticket",
            "done",
        ] {
            assert_eq!(classify(skip), None, "{skip}");
        }
    }

    #[test]
    fn backticks() {
        assert_eq!(backticked("a `x.rs` and `y.md` b"), vec!["x.rs", "y.md"]);
        assert_eq!(backticked("no ticks"), Vec::<&str>::new());
        assert_eq!(backticked("odd `one"), Vec::<&str>::new());
    }
}
