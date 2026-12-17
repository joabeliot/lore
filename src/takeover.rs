// `lore takeover` — what someone on another machine needs to continue.
//
// Everything here comes from files that are pushed with the repo (the session
// log, STATE.md, ticket.json), so it works from a fresh clone on a laptop
// after the machine that ran the session went down. Where this clone can
// check a claim (is that commit here? is it on a remote?) it does, and says so.

use crate::hook::{current_turn, edited_path, totals, TURN_SUMMARY};
use crate::project::find_any_lore_dir;
use crate::sessionlog::{self, Entry, LogFile};
use serde_json::{json, Value};
use std::path::Path;

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The last recorded `git: <branch> @ <head>, N uncommitted, M unpushed` line.
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    pub branch: String,
    pub head: String,
    pub uncommitted: u32,
    /// None when the branch had no upstream.
    pub unpushed: Option<u32>,
    pub at: String,
}

pub fn recorded_git(entries: &[Entry]) -> Option<Recorded> {
    let re =
        regex::Regex::new(r"(?m)^git: (.+) @ (\S+|\(no commits\)), (\d+) uncommitted, (?:(\d+) unpushed|no upstream)$")
            .unwrap();
    entries.iter().rev().find_map(|e| {
        let c = re.captures(&e.text)?;
        Some(Recorded {
            branch: c[1].to_string(),
            head: c[2].to_string(),
            uncommitted: c[3].parse().ok()?,
            unpushed: c.get(4).and_then(|m| m.as_str().parse().ok()),
            at: e.ts.clone(),
        })
    })
}

fn ago(ts: &str) -> String {
    let Some(t) = sessionlog::parse_ts(ts) else {
        return String::new();
    };
    let mins = (chrono::Utc::now() - t).num_minutes().max(0);
    match mins {
        0 => "just now".to_string(),
        m if m < 60 => format!("{m} min ago"),
        m if m < 48 * 60 => format!("{} h ago", m / 60),
        m => format!("{} days ago", m / (24 * 60)),
    }
}

/// The `**Next:**` block of STATE.md (or a legacy CONTEXT.md header).
fn next_from_state(lore: &Path) -> Option<(String, String)> {
    for file in ["STATE.md", "CONTEXT.md"] {
        let Ok(text) = std::fs::read_to_string(lore.join(file)) else {
            continue;
        };
        let mut out: Vec<&str> = Vec::new();
        let mut on = false;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("**Next:**") {
                on = true;
                if !rest.trim().is_empty() {
                    out.push(rest.trim());
                }
            } else if on {
                if line.starts_with("**") || line.starts_with('#') || line.trim() == "---" {
                    break;
                }
                if !line.trim().is_empty() {
                    out.push(line);
                }
            }
        }
        if !out.is_empty() {
            return Some((format!("lore/{file}"), out.join("\n")));
        }
    }
    None
}

/// A next step someone wrote into the log: the newest entry with a line
/// starting `Next:` / `Next step:`.
fn next_from_log(entries: &[Entry]) -> Option<&Entry> {
    entries.iter().rev().find(|e| {
        e.text.lines().any(|l| {
            let l = l.trim_start().trim_start_matches("said: ").to_lowercase();
            l.starts_with("next:") || l.starts_with("next step:") || l.starts_with("**next")
        })
    })
}

fn tickets_in_progress(lore: &Path) -> Vec<Value> {
    let path = lore.join("workspace/ticket.json");
    let Ok(v) = std::fs::read_to_string(&path)
        .map_err(|_| ())
        .and_then(|s| serde_json::from_str::<Value>(&s).map_err(|_| ()))
    else {
        return Vec::new();
    };
    v["tickets"]
        .as_array()
        .map(|ts| {
            ts.iter()
                .filter(|t| matches!(t["status"].as_str(), Some("inprogress" | "review" | "blocked")))
                .map(|t| json!({"id": t["id"], "name": t["name"], "status": t["status"], "assigned_to": t["assigned_to"]}))
                .collect()
        })
        .unwrap_or_default()
}

/// The session to take over: the named one, else the agent session with the
/// newest entry, else the newest file of any kind.
fn pick<'a>(files: &'a [LogFile], session: Option<&str>) -> anyhow::Result<Option<&'a LogFile>> {
    let last = |f: &&LogFile| f.entries.last().map(|e| e.ts.clone()).unwrap_or_default();
    if let Some(s) = session {
        return files
            .iter()
            .filter(|f| f.meta.session.starts_with(s))
            .max_by_key(last)
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("no logged session starts with '{s}'"));
    }
    Ok(files
        .iter()
        .filter(|f| !f.meta.session.is_empty() && !f.entries.is_empty())
        .max_by_key(last)
        .or_else(|| files.iter().filter(|f| !f.entries.is_empty()).max_by_key(last)))
}

pub fn build(lore: &Path, session: Option<&str>, prompts: usize) -> anyhow::Result<Value> {
    let root = lore.parent().unwrap_or(lore);
    let files = sessionlog::read_files(lore, false);
    let project = crate::project::project_name(lore);
    let tickets = tickets_in_progress(lore);
    let state_next = next_from_state(lore);
    let Some(f) = pick(&files, session)? else {
        return Ok(json!({
            "project": project,
            "session": Value::Null,
            "tickets": tickets,
            "next": state_next.as_ref().map(|(from, text)| json!({"from": from, "text": text})),
            "note": "no session log yet (lore/log/sessions/ is empty): install the hooks with ./install.sh --claude",
        }));
    };
    let entries = &f.entries;
    let user_prompts: Vec<&Entry> = entries.iter().filter(|e| e.kind == "user").collect();
    let shown_prompts = &user_prompts[user_prompts.len().saturating_sub(prompts)..];
    let last_prompt_at = entries
        .iter()
        .rposition(|e| e.kind == "user")
        .map(|i| i + 1)
        .unwrap_or(0);
    let since: Vec<&Entry> = entries[last_prompt_at..].iter().collect();
    let turn_done = since
        .iter()
        .any(|e| e.kind == "agent" && e.text.starts_with(TURN_SUMMARY));
    let open_turn = current_turn(entries);
    let ended = entries
        .iter()
        .rev()
        .take(2)
        .any(|e| e.text.starts_with("session ended"));

    let mut touched: Vec<String> = Vec::new();
    for e in entries.iter().filter(|e| e.kind == "tool") {
        if let Some(p) = edited_path(&e.text) {
            if !touched.contains(&p) {
                touched.push(p);
            }
        }
    }
    let all = totals(entries.iter().filter(|e| e.kind == "tool").map(|e| e.text.as_str()));
    let recorded = recorded_git(entries);
    let branch = recorded
        .as_ref()
        .map(|r| r.branch.clone())
        .unwrap_or_else(|| f.meta.branch.clone());
    let head = recorded
        .as_ref()
        .map(|r| r.head.clone())
        .unwrap_or_else(|| f.meta.head.clone());

    // What this clone can confirm.
    let here = sessionlog::machine();
    let same_machine = here == f.meta.machine;
    let is_repo = git(root, &["rev-parse", "--git-dir"]).is_some();
    let head_known = !head.is_empty() && head != "(no commits)";
    let head_here = is_repo && head_known && git(root, &["cat-file", "-e", &format!("{head}^{{commit}}")]).is_some();
    let on_remote: Vec<String> = if head_here {
        git(root, &["branch", "-r", "--contains", &head])
            .map(|s| {
                s.lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty() && !l.contains("->"))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let files_here: Vec<Value> = touched
        .iter()
        .map(|p| {
            let status = if !is_repo || Path::new(p).is_absolute() || p.starts_with("~/") {
                "outside this repo".to_string()
            } else {
                match git(root, &["status", "--porcelain", "--", p]) {
                    Some(s) if s.is_empty() => {
                        if root.join(p).exists() {
                            "committed here".to_string()
                        } else {
                            "not in this checkout".to_string()
                        }
                    }
                    Some(_) => "uncommitted here".to_string(),
                    None => "unknown".to_string(),
                }
            };
            json!({"path": p, "here": status})
        })
        .collect();

    let mut warnings: Vec<String> = Vec::new();
    if let Some(r) = &recorded {
        if r.uncommitted > 0 && !same_machine {
            warnings.push(format!(
                "{} uncommitted file(s) existed only on {} when the log last recorded git state ({}); they are not in any clone until someone there commits and pushes",
                r.uncommitted, f.meta.machine, r.at
            ));
        }
        match r.unpushed {
            Some(n) if n > 0 && !head_here => warnings.push(format!(
                "{n} commit(s) on {} were not pushed from {} (HEAD {} is not in this clone)",
                r.branch, f.meta.machine, r.head
            )),
            None if !head_here && head_known => warnings.push(format!(
                "branch {} had no upstream on {} and HEAD {} is not in this clone: it was never pushed",
                r.branch, f.meta.machine, r.head
            )),
            _ => {}
        }
    }
    if head_known && is_repo && !head_here {
        warnings.push(format!(
            "commit {head} is not in this clone — `git fetch --all` first; if it is still missing it was never pushed"
        ));
    }
    if !turn_done && !since.is_empty() && !ended {
        warnings.push(
            "the last turn has no summary: the session stopped mid-turn (crash, power loss or still running)"
                .to_string(),
        );
    } else if !turn_done && since.is_empty() && !user_prompts.is_empty() {
        warnings.push(
            "the last prompt has nothing after it: the agent had not acted yet (or the session died right there)"
                .to_string(),
        );
    }

    // The log itself: is it anywhere but here?
    if is_repo {
        let log_dirty = git(root, &["status", "--porcelain", "--", &f.rel]).is_some_and(|s| !s.is_empty());
        let log_unpushed = !log_dirty
            && git(root, &["rev-list", "--count", "@{upstream}..HEAD", "--", &f.rel]).is_none_or(|n| n != "0");
        if log_dirty {
            warnings.push(format!(
                "this session's log is not committed: it exists only on {here}. `lore sync --push` gets it off this machine"
            ));
        } else if log_unpushed {
            warnings.push(format!(
                "this session's log is committed but not pushed from {here}: `lore sync --push`"
            ));
        }
    }

    let mut commands: Vec<String> = Vec::new();
    if head_known && !branch.is_empty() && branch != "(no branch)" && branch != "(detached)" {
        commands.push("git fetch --all --prune".to_string());
        commands.push(format!("git checkout {branch}"));
        commands.push("git pull --ff-only".to_string());
        commands.push(format!("git log -1 --format='%h %s'   # expect {head}"));
    } else if head_known {
        commands.push("git fetch --all --prune".to_string());
        commands.push(format!("git checkout {head}"));
    }
    if !same_machine && !f.meta.session.is_empty() {
        commands.push("lore log show --last 40      # the full trail".to_string());
    }

    let log_next = next_from_log(entries);
    let last_said = entries
        .iter()
        .rev()
        .find(|e| e.kind == "agent" && e.text.contains("\nsaid: "))
        .and_then(|e| e.text.split_once("\nsaid: ").map(|(_, s)| s.to_string()));

    let strip = |e: &Entry| json!({"ts": e.ts, "offset": e.offset, "kind": e.kind, "actor": e.actor, "text": e.text});
    Ok(json!({
        "project": project,
        "session": {
            "id": f.meta.session,
            "actor": f.meta.actor,
            "user": f.meta.user,
            "agent": f.meta.agent,
            "model": f.meta.model,
            "machine": f.meta.machine,
            "cwd": f.meta.cwd,
            "branch_at_start": f.meta.branch,
            "head_at_start": f.meta.head,
            "started": f.meta.started,
            "last_activity": entries.last().map(|e| e.ts.clone()),
            "ended": ended,
            "log": f.rel,
            "entries": entries.len(),
        },
        "here": {"machine": here, "same_machine": same_machine},
        "prompts": shown_prompts.iter().map(|e| strip(e)).collect::<Vec<_>>(),
        "since_last_prompt": since.iter().map(|e| strip(e)).collect::<Vec<_>>(),
        "turn_in_progress": !turn_done && !open_turn.is_empty() && !ended,
        "last_said": last_said,
        "files": files_here,
        "session_totals": {"commands": all.commands, "failed": all.failed, "commits": all.commits, "pushes": all.pushes},
        "git": {
            "recorded": recorded.as_ref().map(|r| json!({
                "branch": r.branch, "head": r.head, "uncommitted": r.uncommitted, "unpushed": r.unpushed, "at": r.at,
            })),
            "branch": branch,
            "head": head,
            "head_in_this_clone": head_here,
            "head_on_remotes": on_remote,
        },
        "tickets": tickets,
        "next": {
            "from_log": log_next.map(strip),
            "from_state": state_next.as_ref().map(|(from, text)| json!({"from": from, "text": text})),
        },
        "warnings": warnings,
        "commands": commands,
    }))
}

fn indent(text: &str, max_lines: usize, max_chars: usize) -> String {
    let mut out = String::new();
    let total = text.lines().count();
    let mut used = 0;
    for (i, line) in text.lines().enumerate() {
        if i >= max_lines || used >= max_chars {
            out.push_str(&format!(
                "    … ({} more lines; `lore log show` has all of it)\n",
                total - i
            ));
            break;
        }
        let shown: String = line.chars().take(max_chars - used).collect();
        used += shown.chars().count();
        out.push_str(&format!("    {shown}\n"));
    }
    out
}

/// `lore takeover [--json] [--session ID] [--prompts N]`.
pub fn cmd_takeover(json_out: bool, session: Option<&str>, prompts: usize) -> anyhow::Result<()> {
    let Some(lore) = find_any_lore_dir(&std::env::current_dir()?) else {
        if json_out {
            println!(
                "{}",
                json!({"project": Value::Null, "session": Value::Null, "note": "no lore/ here or above"})
            );
        } else {
            eprintln!("lore: no lore/ here or above");
        }
        return Ok(());
    };
    let v = build(&lore, session, prompts)?;
    if json_out {
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let s = |x: &Value| x.as_str().unwrap_or("").to_string();
    println!("# Takeover — {}\n", s(&v["project"]));
    if v["session"].is_null() {
        println!("{}\n", s(&v["note"]));
    } else {
        let se = &v["session"];
        println!("## Last session");
        println!("  who      {}", s(&se["actor"]));
        if !s(&se["model"]).is_empty() {
            println!("  model    {}", s(&se["model"]));
        }
        println!(
            "  machine  {}{}",
            s(&se["machine"]),
            if v["here"]["same_machine"] == true {
                " (this machine)"
            } else {
                " (not this machine)"
            }
        );
        println!("  branch   {} @ {}", s(&v["git"]["branch"]), s(&v["git"]["head"]));
        println!("  started  {}", s(&se["started"]));
        let last = s(&se["last_activity"]);
        println!(
            "  last     {} ({}){}",
            last,
            ago(&last),
            if se["ended"] == true {
                " — session ended cleanly"
            } else {
                ""
            }
        );
        println!("  log      {} ({} entries)", s(&se["log"]), se["entries"]);
        if !s(&se["id"]).is_empty() {
            println!(
                "  session  {}  (on that machine: claude --resume {})",
                s(&se["id"]),
                s(&se["id"])
            );
        }

        let warnings = v["warnings"].as_array().cloned().unwrap_or_default();
        if !warnings.is_empty() {
            println!("\n## Watch out");
            for w in &warnings {
                println!("  ! {}", s(w));
            }
        }

        println!("\n## Last user prompts");
        let ps = v["prompts"].as_array().cloned().unwrap_or_default();
        if ps.is_empty() {
            println!("  (none logged)");
        }
        for p in &ps {
            println!("  {} — {}", s(&p["ts"]), s(&p["actor"]));
            print!("{}", indent(&s(&p["text"]), 30, 2000));
        }

        println!("\n## What the agent did since the last prompt");
        let since = v["since_last_prompt"].as_array().cloned().unwrap_or_default();
        if since.is_empty() {
            println!("  (nothing logged)");
        }
        for e in &since {
            let text = s(&e["text"]);
            let mut lines = text.lines();
            println!(
                "  {} {:<5} {}",
                s(&e["ts"]).get(11..19).unwrap_or(""),
                s(&e["kind"]),
                lines.next().unwrap_or("")
            );
            let rest: Vec<&str> = lines.collect();
            for line in rest.iter().take(12) {
                println!("        {}", line.chars().take(400).collect::<String>());
            }
            if rest.len() > 12 {
                println!(
                    "        … ({} more lines; `lore log show` has all of it)",
                    rest.len() - 12
                );
            }
        }

        let files = v["files"].as_array().cloned().unwrap_or_default();
        println!("\n## Files changed in the session ({})", files.len());
        for f in &files {
            println!("  {:<48} {}", s(&f["path"]), s(&f["here"]));
        }
        let g = &v["git"];
        println!("\n## Is the work committed and pushed?");
        match g["recorded"].as_object() {
            Some(r) => println!(
                "  recorded on {} at {}: {} @ {}, {} uncommitted, {}",
                s(&se["machine"]),
                s(&r["at"]),
                s(&r["branch"]),
                s(&r["head"]),
                r["uncommitted"],
                match r["unpushed"].as_u64() {
                    Some(n) => format!("{n} unpushed"),
                    None => "no upstream".to_string(),
                }
            ),
            None => println!("  no git state was recorded after the session started (no turn finished)"),
        }
        if g["head_in_this_clone"] == true {
            let remotes: Vec<String> = g["head_on_remotes"]
                .as_array()
                .map(|a| a.iter().map(s).collect())
                .unwrap_or_default();
            println!(
                "  checked here: {} is in this clone, {}",
                s(&g["head"]),
                if remotes.is_empty() {
                    "on no remote branch (not pushed)".to_string()
                } else {
                    format!("pushed ({})", remotes.join(", "))
                }
            );
        } else if !s(&g["head"]).is_empty() {
            println!("  checked here: {} is NOT in this clone", s(&g["head"]));
        }
        let commits: Vec<String> = v["session_totals"]["commits"]
            .as_array()
            .map(|a| a.iter().map(s).collect())
            .unwrap_or_default();
        if !commits.is_empty() {
            println!("  commits made in the session: {}", commits.join(", "));
        }
    }

    let tickets = v["tickets"].as_array().cloned().unwrap_or_default();
    println!("\n## Tickets in progress");
    if tickets.is_empty() {
        println!("  (none)");
    }
    for t in &tickets {
        println!(
            "  {:<8} {:<10} {}{}",
            s(&t["id"]),
            s(&t["status"]),
            s(&t["name"]),
            t["assigned_to"]
                .as_str()
                .map(|a| format!("  [{a}]"))
                .unwrap_or_default()
        );
    }

    println!("\n## Next step");
    let mut any = false;
    if let Some(e) = v["next"]["from_log"].as_object() {
        any = true;
        println!("  from the log ({} — {}):", s(&e["ts"]), s(&e["actor"]));
        print!("{}", indent(&s(&e["text"]), 20, 2000));
    } else if let Some(said) = v["last_said"].as_str() {
        any = true;
        println!("  the agent's last message:");
        print!("{}", indent(said, 20, 2000));
    }
    let from_state = if v["next"]["from_state"].is_object() {
        &v["next"]["from_state"]
    } else {
        &v["next"]
    };
    if let Some(text) = from_state["text"].as_str() {
        any = true;
        println!("  {} says:", s(&from_state["from"]));
        print!("{}", indent(text, 20, 2000));
    }
    if !any {
        println!("  (nothing recorded — read the last prompts above)");
    }

    let commands = v["commands"].as_array().cloned().unwrap_or_default();
    if !commands.is_empty() {
        println!("\n## To get the same state");
        for c in &commands {
            println!("  {}", s(c));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(kind: &str, text: &str) -> Entry {
        Entry {
            ts: "2026-12-17T03:04:05Z".into(),
            offset: "+00:00".into(),
            kind: kind.into(),
            actor: "a".into(),
            text: text.into(),
            session: None,
            file: String::new(),
        }
    }

    #[test]
    fn the_last_git_line_is_what_was_recorded() {
        let es = vec![
            e(
                "agent",
                "turn summary: x.\ngit: main @ 1111111, 0 uncommitted, 0 unpushed",
            ),
            e(
                "agent",
                "turn summary: y.\ngit: feat/a b @ 2222222, 3 uncommitted, no upstream\nsaid: done",
            ),
        ];
        let r = recorded_git(&es).unwrap();
        assert_eq!(
            (r.branch.as_str(), r.head.as_str(), r.uncommitted, r.unpushed),
            ("feat/a b", "2222222", 3, None)
        );
        assert_eq!(recorded_git(&es[..1]).unwrap().unpushed, Some(0));
        assert!(recorded_git(&[e("user", "git: is fun")]).is_none());
    }

    #[test]
    fn a_next_line_in_the_log_is_found() {
        let es = vec![
            e("note", "Next: run the migration"),
            e("tool", "$ ls"),
            e("agent", "turn summary: x.\nsaid: Next step: review the PR"),
        ];
        assert!(next_from_log(&es).unwrap().text.contains("review the PR"));
        assert!(next_from_log(&es[1..2]).is_none());
    }
}
