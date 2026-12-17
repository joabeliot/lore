// Lore as the hub of the three tools (link contract §2 and §3).
//
//   lore status [--json]   lore's own status, in the shape Keel and FML share
//   probe()                `keel status --json` / `fml status --json`, when
//                          those binaries are on PATH — for `lore context`'s
//                          Tools section and `lore doctor`
//
// The other tools are optional. A missing binary is silence; a slow, failing
// or garbled one is a single line, never an error.

use crate::project::find_any_lore_dir;
use crate::sessionlog;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const SIBLINGS: [&str; 2] = ["keel", "fml"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    /// `error`, `warn` or `info`.
    pub level: String,
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Status {
    pub tool: String,
    #[serde(default)]
    pub version: String,
    pub ok: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub items: Vec<Item>,
}

fn item(level: &str, id: &str, text: impl Into<String>) -> Item {
    Item {
        level: level.to_string(),
        id: id.to_string(),
        text: text.into(),
    }
}

// ─── the other tools ────────────────────────────────────────────────────────

/// What asking a sibling tool for its status came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Probe {
    Status(Status),
    /// It is installed but did not answer usefully: why, in a few words.
    Failed(String),
}

fn enabled() -> bool {
    std::env::var("LORE_NO_TOOLS").map_or(true, |v| v != "1")
}

fn timeout() -> Duration {
    Duration::from_millis(
        std::env::var("LORE_TOOL_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10_000),
    )
}

/// `name` as an executable file on PATH.
pub fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn kill_group(pid: u32) {
    unsafe {
        libc::kill(-(pid as i32), libc::SIGKILL);
    }
}

/// Run `<bin> status --json` in `cwd` and read its stdout as a Status.
fn ask(bin: &Path, name: &str, cwd: &Path, limit: Duration) -> Probe {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(bin);
    cmd.args(["status", "--json"])
        .current_dir(cwd)
        // The other tool must not log its own status check back into lore.
        .env("LORE_LOG", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Probe::Failed(format!("could not run: {e}")),
    };
    let pid = child.id();
    let mut pipe = child.stdout.take();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = pipe.as_mut() {
            let _ = p.take(1024 * 1024).read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if started.elapsed() >= limit => {
                kill_group(pid);
                let _ = child.wait();
                return Probe::Failed(format!("status timed out after {}s", limit.as_secs_f32().round()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => return Probe::Failed(format!("status failed: {e}")),
        }
    };
    let out = match rx.recv_timeout(Duration::from_secs(1)) {
        Ok(b) => b,
        Err(_) => {
            kill_group(pid);
            return Probe::Failed("status left its output open".to_string());
        }
    };
    match serde_json::from_slice::<Status>(&out) {
        Ok(mut s) => {
            if s.tool.is_empty() {
                s.tool = name.to_string();
            }
            Probe::Status(s)
        }
        Err(_) => Probe::Failed(match status.code() {
            Some(0) => "status printed something that is not the shared JSON".to_string(),
            Some(c) => format!("status exited {c} without the shared JSON"),
            None => "status was killed".to_string(),
        }),
    }
}

/// Ask every sibling tool that is installed, at the same time.
pub fn probe(cwd: &Path) -> Vec<(String, Probe)> {
    if !enabled() {
        return Vec::new();
    }
    let limit = timeout();
    let handles: Vec<_> = SIBLINGS
        .iter()
        .filter_map(|name| on_path(name).map(|bin| (name.to_string(), bin)))
        .map(|(name, bin)| {
            let cwd = cwd.to_path_buf();
            let n = name.clone();
            (name, std::thread::spawn(move || ask(&bin, &n, &cwd, limit)))
        })
        .collect();
    handles
        .into_iter()
        .map(|(name, h)| {
            let p = h
                .join()
                .unwrap_or_else(|_| Probe::Failed("status check crashed".to_string()));
            (name, p)
        })
        .collect()
}

/// One line per tool, for `lore context`.
pub fn tool_lines(cwd: &Path) -> Vec<String> {
    probe(cwd)
        .into_iter()
        .map(|(name, p)| match p {
            Probe::Status(s) => {
                let errors = s.items.iter().filter(|i| i.level == "error").count();
                let warns = s.items.iter().filter(|i| i.level == "warn").count();
                let mut line = format!(
                    "{name}{}: {} — {}",
                    if s.version.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", s.version)
                    },
                    if s.ok { "ok" } else { "NOT OK" },
                    if s.summary.is_empty() {
                        "(no summary)"
                    } else {
                        s.summary.lines().next().unwrap_or("")
                    }
                );
                if errors + warns > 0 {
                    line.push_str(&format!(" [{errors} error(s), {warns} warning(s): `{name} status`]"));
                }
                line
            }
            Probe::Failed(why) => format!("{name}: {why}"),
        })
        .collect()
}

/// The other tools' error and warn items as (tool, id, level, text) — for doctor.
pub fn tool_findings(cwd: &Path) -> Vec<(String, String, String, String)> {
    let mut out = Vec::new();
    for (name, p) in probe(cwd) {
        match p {
            Probe::Status(s) => {
                for i in s.items.into_iter().filter(|i| i.level == "error" || i.level == "warn") {
                    out.push((name.clone(), i.id, i.level, i.text));
                }
            }
            Probe::Failed(why) => out.push((name.clone(), "status".to_string(), "warn".to_string(), why)),
        }
    }
    out
}

// ─── lore's own status ──────────────────────────────────────────────────────

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

fn days_since_modified(path: &Path) -> Option<i64> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(
        (chrono::Utc::now() - chrono::DateTime::<chrono::Utc>::from(m))
            .num_days()
            .max(0),
    )
}

/// Lore's status for the project at `cwd`; None outside one.
pub fn status(cwd: &Path) -> Option<Status> {
    let lore = find_any_lore_dir(cwd)?;
    let root = lore.parent().unwrap_or(&lore).to_path_buf();
    let mut items = Vec::new();
    let mut bits: Vec<String> = Vec::new();

    // Tickets in progress.
    let ticket_path = lore.join("workspace/ticket.json");
    if ticket_path.exists() {
        match std::fs::read_to_string(&ticket_path)
            .map_err(|e| e.to_string())
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).map_err(|e| e.to_string()))
        {
            Ok(v) => {
                let by = |status: &str| -> Vec<String> {
                    v["tickets"]
                        .as_array()
                        .map(|ts| {
                            ts.iter()
                                .filter(|t| t["status"] == status)
                                .filter_map(|t| t["id"].as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let (inprogress, review, blocked) = (by("inprogress"), by("review"), by("blocked"));
                bits.push(format!("{} in progress", inprogress.len()));
                if !inprogress.is_empty() {
                    items.push(item(
                        "info",
                        "tickets-inprogress",
                        format!("in progress: {}", inprogress.join(", ")),
                    ));
                }
                if !review.is_empty() {
                    items.push(item(
                        "info",
                        "tickets-review",
                        format!("in review: {}", review.join(", ")),
                    ));
                }
                if !blocked.is_empty() {
                    items.push(item(
                        "warn",
                        "tickets-blocked",
                        format!("blocked: {}", blocked.join(", ")),
                    ));
                }
            }
            Err(e) => items.push(item(
                "error",
                "tickets-unreadable",
                format!("lore/workspace/ticket.json: {e}"),
            )),
        }
    }

    // STATE / CONTEXT age, against the newest thing logged.
    let newest_log = sessionlog::read_all(&lore, false).last().map(|e| e.ts.clone());
    let state_file = ["STATE.md", "CONTEXT.md"].into_iter().find(|f| lore.join(f).is_file());
    match state_file {
        Some(f) => {
            let path = lore.join(f);
            let days = days_since_modified(&path).unwrap_or(0);
            let behind = newest_log
                .as_deref()
                .and_then(sessionlog::parse_ts)
                .zip(std::fs::metadata(&path).ok().and_then(|m| m.modified().ok()))
                .is_some_and(|(log, m)| log - chrono::DateTime::<chrono::Utc>::from(m) > chrono::Duration::hours(24));
            bits.push(format!("{f} {days}d old"));
            if behind {
                items.push(item(
                    "warn",
                    "state-stale",
                    format!(
                        "lore/{f} was last changed {days} day(s) ago, and the session log has newer work: rewrite it"
                    ),
                ));
            } else {
                items.push(item(
                    "info",
                    "state-age",
                    format!("lore/{f} last changed {days} day(s) ago"),
                ));
            }
        }
        None => items.push(item("warn", "state-missing", "no lore/STATE.md or lore/CONTEXT.md")),
    }

    // Doctor findings (registered or not, as long as there is a config.yml).
    if lore.join("config.yml").exists() {
        if let Ok(sessions) = crate::models::load_all_sessions() {
            if let Ok(p) = crate::project::Project::from_lore_dir(&lore, &sessions) {
                let n = crate::doctor::own_findings(&p).len();
                if n > 0 {
                    bits.push(format!("{n} doctor finding(s)"));
                    items.push(item(
                        "warn",
                        "doctor",
                        format!("{n} doctor finding(s): run `lore doctor`"),
                    ));
                }
            }
        }
    }

    // Lore that exists only on this machine.
    if git(&root, &["rev-parse", "--git-dir"]).is_some() {
        let dirty = git(&root, &["status", "--porcelain", "--", "lore"])
            .map(|s| s.lines().count())
            .unwrap_or(0);
        if dirty > 0 {
            bits.push(format!("{dirty} lore file(s) uncommitted"));
            items.push(item(
                "warn",
                "lore-uncommitted",
                format!("{dirty} file(s) under lore/ are not committed: they exist only on this machine"),
            ));
        }
        match git(&root, &["rev-list", "--count", "@{upstream}..HEAD", "--", "lore"]) {
            Some(n) => {
                let n: usize = n.trim().parse().unwrap_or(0);
                if n > 0 {
                    bits.push(format!("{n} lore commit(s) unpushed"));
                    items.push(item(
                        "warn",
                        "lore-unpushed",
                        format!("{n} commit(s) touching lore/ are not pushed: nobody else can take over from them"),
                    ));
                }
            }
            None => items.push(item(
                "info",
                "lore-no-upstream",
                "this branch has no upstream: lore here is not pushed anywhere",
            )),
        }
    }

    // The newest session, for orientation.
    let files = sessionlog::read_files(&lore, false);
    if let Some(f) = files
        .iter()
        .filter(|f| !f.entries.is_empty())
        .max_by_key(|f| f.entries.last().map(|e| e.ts.clone()))
    {
        items.push(item(
            "info",
            "last-session",
            format!(
                "last logged: {} at {} ({} entries in {})",
                if f.meta.actor.is_empty() { "?" } else { &f.meta.actor },
                f.entries.last().map(|e| e.ts.as_str()).unwrap_or(""),
                f.entries.len(),
                f.rel
            ),
        ));
    }

    let ok = !items.iter().any(|i| i.level == "error");
    Some(Status {
        tool: "lore".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        ok,
        summary: format!("{}: {}", crate::project::project_name(&lore), bits.join(", ")),
        items,
    })
}

/// `lore status [--json]`. Exit 0 when ok, 1 when not (contract §2).
pub fn cmd_status(json: bool) -> anyhow::Result<()> {
    let s = status(&std::env::current_dir()?).unwrap_or_else(|| Status {
        tool: "lore".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        ok: true,
        summary: "no lore/ here or above".to_string(),
        items: Vec::new(),
    });
    if json {
        println!("{}", serde_json::to_string(&s)?);
    } else {
        println!(
            "lore {} — {} — {}",
            s.version,
            if s.ok { "ok" } else { "NOT OK" },
            s.summary
        );
        for i in &s.items {
            println!("  {:<5} {:<20} {}", i.level, i.id, i.text);
        }
    }
    if !s.ok {
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_shape_parses_with_or_without_optional_fields() {
        let s: Status = serde_json::from_str(
            r#"{"tool":"keel","version":"0.3.0","ok":false,"summary":"preprod: 3 rules fail","items":[{"level":"error","id":"rules","text":"x"}]}"#,
        )
        .unwrap();
        assert!(!s.ok);
        assert_eq!(s.items[0].id, "rules");
        let s: Status = serde_json::from_str(r#"{"tool":"fml","ok":true,"extra":1}"#).unwrap();
        assert!(s.items.is_empty());
        assert!(serde_json::from_str::<Status>(r#"{"hello":"world"}"#).is_err());
    }
}
