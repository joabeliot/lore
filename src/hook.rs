// `lore hook <event>` — Claude Code hook entry points, so the log writes itself.
//
//   session-start      SessionStart        who (actor), model, branch, machine; prints `lore context`
//   user-prompt        UserPromptSubmit    the user's message, verbatim (scrubbed), as the user
//   post-tool          PostToolUse and     what the agent did: edits, commands, commits, pushes, tests
//                      PostToolUseFailure
//   stop               Stop                a turn summary built from the turn's tool entries
//   session-end        SessionEnd          the session's end and the git state it left
//
// The hook's JSON arrives on stdin. Fields relied on (checked against
// https://code.claude.com/docs/en/hooks, 2026-12-17): `session_id`, `cwd`,
// `transcript_path`, `hook_event_name`, `agent_id`/`agent_type` (subagents);
// SessionStart `source`, `model` (optional string id); UserPromptSubmit
// `prompt`; PostToolUse `tool_name`, `tool_input`, `tool_response` (Bash:
// `stdout`, `stderr`, `interrupted`); PostToolUseFailure `error` (first line
// `Exit code N` for Bash), `is_interrupt`; Stop `last_assistant_message`,
// `stop_hook_active`; SessionEnd `reason`.
//
// Rules:
//   - Never break a session: any error (or panic) → a line on stderr, exit 0.
//   - Only session-start prints to stdout (its stdout becomes model context;
//     Stop's stdout is parsed as JSON by Claude Code, so the rest stay silent).
//   - Works in any repo with a `lore/` folder, registered or not. No `lore/`
//     at or above the cwd → nothing happens.
//   - Writes only under `<repo>/lore/` and `~/.lore/`.
//   - File contents and command output are never logged: paths, line counts,
//     the command, its exit status and the first line of a failure.

use crate::project::find_any_lore_dir;
use crate::sessionlog::{self, Meta};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const EVENTS: [&str; 6] = [
    "session-start",
    "user-prompt",
    "post-tool",
    "post-tool-failure",
    "stop",
    "session-end",
];

/// What a session's later hooks need, kept in ~/.lore/hook-sessions/<id>.json
/// so they don't ask git who they are every time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub session_id: String,
    pub lore_dir: String,
    pub file: String,
    pub meta: Meta,
    #[serde(default)]
    pub project_uid: Option<String>,
    #[serde(default)]
    pub project_name: String,
}

fn state_dir() -> PathBuf {
    PathBuf::from(format!(
        "{}/.lore/hook-sessions",
        std::env::var("HOME").unwrap_or_default()
    ))
}

fn state_path(session: &str) -> PathBuf {
    let safe: String = session
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    state_dir().join(format!("{safe}.json"))
}

pub fn load_state(session: &str) -> Option<State> {
    serde_json::from_str(&std::fs::read_to_string(state_path(session)).ok()?).ok()
}

fn save_state(state: &State) -> anyhow::Result<()> {
    crate::store::atomic_write(
        state_path(&state.session_id),
        serde_json::to_string_pretty(state)?.as_bytes(),
    )
}

/// Forget sessions not touched for 30 days. Their logs stay; only the cache goes.
fn prune_states() {
    let Ok(rd) = std::fs::read_dir(state_dir()) else { return };
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 3600);
    for e in rd.flatten() {
        if e.metadata().and_then(|m| m.modified()).is_ok_and(|m| m < cutoff) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

// ─── git ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GitSnapshot {
    pub branch: String,
    /// Short commit id; empty before the first commit.
    pub head: String,
    pub upstream: Option<String>,
    /// Commits not on the upstream; None without one.
    pub ahead: Option<u32>,
    /// Changed or untracked files, not counting lore's own log.
    pub dirty: usize,
}

/// Branch, HEAD, upstream distance and dirty count from one `git status`.
pub fn git_snapshot(dir: &Path) -> Option<GitSnapshot> {
    let out = std::process::Command::new("git")
        .args(["status", "--porcelain=v2", "--branch"])
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_git_status(&String::from_utf8_lossy(&out.stdout)))
}

pub fn parse_git_status(text: &str) -> GitSnapshot {
    let mut g = GitSnapshot::default();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("# branch.oid ") {
            if v != "(initial)" {
                g.head = v.chars().take(7).collect();
            }
        } else if let Some(v) = line.strip_prefix("# branch.head ") {
            g.branch = v.to_string();
        } else if let Some(v) = line.strip_prefix("# branch.upstream ") {
            g.upstream = Some(v.to_string());
        } else if let Some(v) = line.strip_prefix("# branch.ab ") {
            g.ahead = v
                .split_whitespace()
                .next()
                .and_then(|a| a.trim_start_matches('+').parse().ok());
        } else if !line.starts_with('#') && !line.trim().is_empty() && !line.contains("lore/log/") {
            // The session log is always dirty while a session runs; it is
            // not the work. (`lore status` reports unpushed lore.)
            g.dirty += 1;
        }
    }
    g
}

impl GitSnapshot {
    /// `git: main @ 0e47885, 2 uncommitted, 1 unpushed` — takeover parses this.
    pub fn line(&self) -> String {
        let pushed = match (self.ahead, &self.upstream) {
            (Some(n), _) => format!("{n} unpushed"),
            (None, Some(_)) => "0 unpushed".to_string(),
            (None, None) => "no upstream".to_string(),
        };
        format!(
            "git: {} @ {}, {} uncommitted, {}",
            if self.branch.is_empty() {
                "(no branch)"
            } else {
                &self.branch
            },
            if self.head.is_empty() {
                "(no commits)"
            } else {
                &self.head
            },
            self.dirty,
            pushed
        )
    }
}

// ─── payload helpers ────────────────────────────────────────────────────────

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The model id of a session whose SessionStart didn't carry one: the last
/// `"model":"…"` in the tail of the transcript.
fn model_from_transcript(path: &str) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let re = regex::Regex::new(r#""model"\s*:\s*"([A-Za-z0-9._:/\[\]-]+)""#).ok()?;
    re.captures_iter(&text)
        .map(|c| c[1].to_string())
        .filter(|m| m != "<synthetic>")
        .last()
}

/// A path as the log shows it: relative to the project, else `~/…`, else whole.
fn show_path(path: &str, root: &Path) -> String {
    let p = Path::new(path);
    let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    for base in [root, canon_root.as_path()] {
        if let Ok(rel) = p.strip_prefix(base) {
            return rel.to_string_lossy().to_string();
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            if let Ok(rel) = p.strip_prefix(&home) {
                return format!("~/{}", rel.to_string_lossy());
            }
        }
    }
    path.to_string()
}

fn line_count(s: &str) -> usize {
    if s.is_empty() {
        0
    } else {
        s.trim_end_matches('\n').split('\n').count()
    }
}

fn first_line(s: &str, max: usize) -> String {
    let l = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut out: String = l.chars().take(max).collect();
    if out.len() < l.len() {
        out.push('…');
    }
    out
}

fn cut(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if out.len() < s.len() {
        out.push_str(" …[cut]");
    }
    out
}

const READ_TOOLS: [&str; 16] = [
    "Read",
    "Grep",
    "Glob",
    "LS",
    "WebFetch",
    "WebSearch",
    "TodoWrite",
    "ToolSearch",
    "TaskOutput",
    "BashOutput",
    "NotebookRead",
    "ListMcpResourcesTool",
    "ReadMcpResourceTool",
    "TaskList",
    "TaskGet",
    "LSP",
];

fn test_re() -> regex::Regex {
    regex::Regex::new(
        r"\b(cargo\s+(test|nextest)|(npm|pnpm|yarn|bun)\s+(run\s+)?test|pytest|go\s+test|flutter\s+test|dart\s+test|jest|vitest|deno\s+test|make\s+(test|check)|fml\s+run|lore\s+inspect)\b",
    )
    .unwrap()
}

/// One compact entry for a tool call, or None when it isn't worth a line
/// (reads and searches, unless `LORE_LOG_READS=1`).
pub fn describe_tool(payload: &Value, root: &Path, log_reads: bool) -> Option<String> {
    let name = str_of(payload, "tool_name")?;
    let input = payload.get("tool_input").cloned().unwrap_or(Value::Null);
    let resp = payload.get("tool_response").cloned().unwrap_or(Value::Null);
    // A failed call: PostToolUseFailure carries `error`; a PostToolUse that
    // runs after a failure has the error text as its `tool_response`.
    let error: Option<String> = str_of(payload, "error")
        .map(str::to_string)
        .or_else(|| resp.as_str().filter(|_| !name.starts_with("mcp__")).map(str::to_string))
        .filter(|_| {
            str_of(payload, "hook_event_name") == Some("PostToolUseFailure")
                || payload.get("error").is_some()
                || resp.is_string()
        });
    let failed = |what: String| match &error {
        Some(e) => format!("{what} — failed: {}", first_line(e, 200)),
        None => what,
    };
    let path = |key: &str| {
        str_of(&input, key)
            .map(|p| show_path(p, root))
            .unwrap_or_else(|| "?".into())
    };

    let text = match name {
        "Edit" => {
            let (old, new) = (
                str_of(&input, "old_string").unwrap_or(""),
                str_of(&input, "new_string").unwrap_or(""),
            );
            failed(format!(
                "edit {} (+{} -{})",
                path("file_path"),
                line_count(new),
                line_count(old)
            ))
        }
        "MultiEdit" => {
            let edits = input
                .get("edits")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let (mut add, mut del) = (0, 0);
            for e in &edits {
                add += line_count(str_of(e, "new_string").unwrap_or(""));
                del += line_count(str_of(e, "old_string").unwrap_or(""));
            }
            failed(format!(
                "edit {} (+{add} -{del}, {} edits)",
                path("file_path"),
                edits.len()
            ))
        }
        "Write" => {
            let kind = match str_of(&resp, "type") {
                Some("create") => ", new file",
                _ => "",
            };
            failed(format!(
                "write {} ({} lines{kind})",
                path("file_path"),
                line_count(str_of(&input, "content").unwrap_or(""))
            ))
        }
        "NotebookEdit" => failed(format!("edit {} (notebook cell)", path("notebook_path"))),
        "Bash" | "PowerShell" => describe_shell(payload, &input, &resp, error.as_deref()),
        "Agent" | "Task" => failed(format!(
            "agent {}: {}",
            str_of(&input, "subagent_type").unwrap_or("general"),
            first_line(str_of(&input, "description").unwrap_or(""), 120)
        )),
        "Skill" => failed(format!("skill {}", str_of(&input, "skill").unwrap_or("?"))),
        n if READ_TOOLS.contains(&n) => {
            if !log_reads {
                return None;
            }
            let what = ["file_path", "pattern", "path", "url", "query"]
                .iter()
                .find_map(|k| str_of(&input, k))
                .unwrap_or("");
            let what = if n == "Read" {
                show_path(what, root)
            } else {
                first_line(what, 160)
            };
            failed(format!("{} {what}", n.to_lowercase()).trim_end().to_string())
        }
        n if n.starts_with("mcp__") => {
            let mut parts = n.splitn(3, "__").skip(1);
            let (server, tool) = (parts.next().unwrap_or("?"), parts.next().unwrap_or("?"));
            let reads = [
                "get", "list", "read", "search", "query", "fetch", "describe", "find", "view",
            ];
            let lower = tool.to_lowercase();
            if !log_reads && error.is_none() && lower.split('_').any(|w| reads.contains(&w)) {
                return None;
            }
            failed(format!("mcp {server}/{tool}"))
        }
        n => failed(format!("tool {n}")),
    };
    let who = str_of(payload, "agent_type").or_else(|| str_of(payload, "agent_id").map(|_| "subagent"));
    Some(match who {
        Some(a) => format!("[{}] {text}", crate::actor::clean(a)),
        None => text,
    })
}

fn describe_shell(payload: &Value, input: &Value, resp: &Value, error: Option<&str>) -> String {
    let command = str_of(input, "command").unwrap_or("").trim();
    let mut s = format!("$ {}", cut(command, 2000));
    if input.get("run_in_background").and_then(Value::as_bool) == Some(true) {
        s.push_str("\n→ started in the background");
        return s;
    }
    let is_test = test_re().is_match(command);
    if let Some(e) = error {
        let mut lines = e.lines();
        let head = lines.next().unwrap_or("").trim();
        let code = head.strip_prefix("Exit code ").map(str::trim);
        let detail = match code {
            Some(_) => first_line(&lines.collect::<Vec<_>>().join("\n"), 200),
            None => first_line(e, 200),
        };
        let interrupted = payload.get("is_interrupt").and_then(Value::as_bool) == Some(true);
        s.push_str(&format!(
            "\n→ {}{}{}",
            if is_test { "tests failed, " } else { "" },
            match (interrupted, code) {
                (true, _) => "interrupted".to_string(),
                (false, Some(c)) => format!("exit {c}"),
                (false, None) => "failed".to_string(),
            },
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        ));
        return s;
    }
    if resp.get("interrupted").and_then(Value::as_bool) == Some(true) {
        s.push_str("\n→ interrupted");
        return s;
    }
    let stdout = str_of(resp, "stdout").unwrap_or("");
    let stderr = str_of(resp, "stderr").unwrap_or("");
    let git = |verb: &str| {
        regex::Regex::new(&format!(r"\bgit\b[^|;&\n]*\b{verb}\b"))
            .unwrap()
            .is_match(command)
    };
    if git("commit") {
        let re = regex::Regex::new(r"(?m)^\[([^\]\s]+)(?: \([^)]*\))? ([0-9a-f]{7,40})\] (.*)$").unwrap();
        for c in re.captures_iter(stdout) {
            s.push_str(&format!(
                "\n→ commit {} on {}: {}",
                &c[2],
                &c[1],
                first_line(&c[3], 160)
            ));
        }
    }
    if git("push") {
        // `   0e47885..62390d4  main -> main` / ` * [new branch]      x -> x`
        let re = regex::Regex::new(
            r"(?m)^\s*[ +*!=-]?\s*(?:\[[^\]]+\]|([0-9a-f]{7,40})\.{2,3}([0-9a-f]{7,40}))\s+(\S+) -> (\S+)",
        )
        .unwrap();
        let both = format!("{stderr}\n{stdout}");
        let mut any = false;
        for c in re.captures_iter(&both) {
            any = true;
            let at = c.get(2).map(|h| format!(" @ {}", h.as_str())).unwrap_or_default();
            s.push_str(&format!("\n→ push {} -> {}{at}", &c[3], &c[4]));
        }
        if !any && !both.contains("Everything up-to-date") {
            s.push_str("\n→ push");
        }
    }
    if is_test {
        s.push_str("\n→ tests passed");
    }
    s
}

// ─── the session ────────────────────────────────────────────────────────────

struct Ctx {
    payload: Value,
    cwd: PathBuf,
    lore_dir: PathBuf,
    session: Option<String>,
    agent: String,
}

impl Ctx {
    fn root(&self) -> &Path {
        self.lore_dir.parent().unwrap_or(&self.lore_dir)
    }

    /// The session's state: cached, else rebuilt (from a log file pulled from
    /// another machine, or from scratch). `fresh` says a new file was started.
    fn state(&self) -> anyhow::Result<(State, bool)> {
        let Some(sid) = self.session.clone() else {
            // No session id (a hook run by hand): a per-actor day file.
            let actor = self.actor(None);
            let (path, mut meta) = sessionlog::day_file(&self.lore_dir, &actor);
            meta.user = crate::actor::user_in(&self.cwd);
            let (uid, name) = sessionlog::project_identity(&self.lore_dir);
            return Ok((
                State {
                    session_id: String::new(),
                    lore_dir: self.lore_dir.to_string_lossy().to_string(),
                    file: path.to_string_lossy().to_string(),
                    meta,
                    project_uid: uid,
                    project_name: name,
                },
                false,
            ));
        };
        if let Some(s) = load_state(&sid) {
            if Path::new(&s.lore_dir) == self.lore_dir && Path::new(&s.file).exists() {
                return Ok((s, false));
            }
        }
        let (uid, name) = sessionlog::project_identity(&self.lore_dir);
        if let Some((path, meta)) = sessionlog::find_session_file(&self.lore_dir, &sid) {
            let state = State {
                session_id: sid,
                lore_dir: self.lore_dir.to_string_lossy().to_string(),
                file: path.to_string_lossy().to_string(),
                meta,
                project_uid: uid,
                project_name: name,
            };
            save_state(&state)?;
            return Ok((state, false));
        }
        let model = str_of(&self.payload, "model")
            .map(str::to_string)
            .or_else(|| str_of(&self.payload, "transcript_path").and_then(model_from_transcript))
            .unwrap_or_default();
        let git = git_snapshot(&self.cwd).unwrap_or_default();
        let user = crate::actor::user_in(&self.cwd);
        let meta = Meta {
            session: sid.clone(),
            actor: self.actor(Some((&user, &model))),
            user,
            agent: self.agent.clone(),
            model,
            machine: sessionlog::machine(),
            branch: git.branch,
            head: git.head,
            cwd: self.cwd.to_string_lossy().to_string(),
            started: sessionlog::now_utc(),
        };
        let state = State {
            session_id: sid,
            lore_dir: self.lore_dir.to_string_lossy().to_string(),
            file: sessionlog::session_file(&self.lore_dir, &meta)
                .to_string_lossy()
                .to_string(),
            meta,
            project_uid: uid,
            project_name: name,
        };
        save_state(&state)?;
        Ok((state, true))
    }

    /// The agent's actor string. `LORE_ACTOR` wins when something upstream
    /// (an SDK wrapper) already decided it.
    fn actor(&self, known: Option<(&str, &str)>) -> String {
        if let Some(a) = std::env::var("LORE_ACTOR")
            .ok()
            .map(|a| crate::actor::clean(&a))
            .filter(|a| !a.is_empty())
        {
            return a;
        }
        match known {
            Some((user, model)) => crate::actor::compose(user, &self.agent, model),
            None => crate::actor::compose(&crate::actor::user_in(&self.cwd), &self.agent, ""),
        }
    }

    fn log(&self, state: &State, kind: &str, actor: &str, text: &str) -> anyhow::Result<()> {
        let entry = sessionlog::append(Path::new(&state.file), &state.meta, kind, actor, text)?;
        let first = entry.text.lines().next().unwrap_or("");
        let mut detail: String = first.chars().take(200).collect();
        if detail.len() < first.len() || entry.text.lines().count() > 1 {
            detail.push('…');
        }
        let _ = crate::events::append(&crate::events::Event {
            ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            session: state.project_uid.clone(),
            project: Some(state.project_name.clone()),
            ticket: None,
            actor: entry.actor,
            action: "log.add".to_string(),
            result: entry.kind,
            detail: Some(detail),
        });
        Ok(())
    }

    fn start_text(&self, state: &State, how: &str) -> String {
        let m = &state.meta;
        format!(
            "session {how}: model {}, branch {} @ {}, cwd {}, machine {}",
            if m.model.is_empty() { "unknown" } else { &m.model },
            if m.branch.is_empty() { "(none)" } else { &m.branch },
            if m.head.is_empty() { "(no commits)" } else { &m.head },
            m.cwd,
            m.machine
        )
    }

    /// The state, logging the session's first line when this hook is the
    /// first to see it (hooks installed mid-session, or a missed SessionStart).
    fn joined(&self) -> anyhow::Result<State> {
        let (state, fresh) = self.state()?;
        if fresh {
            let text = self.start_text(&state, "joined (first hook seen mid-session)");
            self.log(&state, "agent", &state.meta.actor, &text)?;
        }
        Ok(state)
    }
}

fn session_start(ctx: &Ctx) -> anyhow::Result<()> {
    let source = str_of(&ctx.payload, "source").unwrap_or("startup").to_string();
    let (mut state, fresh) = ctx.state()?;
    if fresh {
        let text = ctx.start_text(&state, &format!("started ({source})"));
        ctx.log(&state, "agent", &state.meta.actor, &text)?;
    } else {
        // Same session again: resumed, compacted, cleared or forked. A model
        // switch renames the actor from here on.
        let model = str_of(&ctx.payload, "model").map(str::to_string);
        let mut note = format!("session continued ({source})");
        if let Some(m) = model.filter(|m| *m != state.meta.model) {
            state.meta.model = m;
            if std::env::var("LORE_ACTOR").ok().filter(|a| !a.is_empty()).is_none() {
                state.meta.actor = crate::actor::compose(&state.meta.user, &state.meta.agent, &state.meta.model);
            }
            note.push_str(&format!(": model {}", state.meta.model));
        }
        let here = sessionlog::machine();
        if here != state.meta.machine {
            note.push_str(&format!(", now on machine {here} (was {})", state.meta.machine));
            state.meta.machine = here;
        }
        if !state.session_id.is_empty() {
            save_state(&state)?;
        }
        if let Some(g) = git_snapshot(&ctx.cwd) {
            note.push_str(&format!("\n{}", g.line()));
        }
        ctx.log(&state, "agent", &state.meta.actor, &note)?;
    }
    // Later Bash commands in the session (keel, fml, `lore log add`) are
    // attributed to this agent and land in this session's file.
    if let Some(env_file) = std::env::var("CLAUDE_ENV_FILE").ok().filter(|f| !f.is_empty()) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(env_file) {
            let mut lines = format!("export LORE_ACTOR={}\n", crate::actor::sh_quote(&state.meta.actor));
            if !state.session_id.is_empty() {
                lines.push_str(&format!(
                    "export LORE_SESSION={}\n",
                    crate::actor::sh_quote(&state.session_id)
                ));
            }
            let _ = f.write_all(lines.as_bytes());
        }
    }
    prune_states();
    Ok(())
}

fn user_prompt(ctx: &Ctx) -> anyhow::Result<()> {
    let Some(prompt) = str_of(&ctx.payload, "prompt") else {
        return Ok(());
    };
    if prompt.trim().is_empty() {
        return Ok(());
    }
    let state = ctx.joined()?;
    let user = if state.meta.user.is_empty() {
        crate::actor::user_in(&ctx.cwd)
    } else {
        state.meta.user.clone()
    };
    ctx.log(&state, "user", &user, prompt)
}

fn post_tool(ctx: &Ctx) -> anyhow::Result<()> {
    let log_reads = std::env::var("LORE_LOG_READS").is_ok_and(|v| v == "1");
    let Some(text) = describe_tool(&ctx.payload, ctx.root(), log_reads) else {
        return Ok(());
    };
    let state = ctx.joined()?;
    ctx.log(&state, "tool", &state.meta.actor, &text)
}

/// What a turn's tool entries add up to.
#[derive(Debug, Default, PartialEq)]
pub struct TurnTotals {
    pub files: Vec<String>,
    pub commands: usize,
    pub failed: usize,
    pub tests: Vec<String>,
    pub commits: Vec<String>,
    pub pushes: Vec<String>,
    pub agents: usize,
    pub other: usize,
}

/// Strip a `[subagent] ` prefix.
pub fn strip_who(text: &str) -> &str {
    if text.starts_with('[') {
        if let Some(i) = text.find("] ") {
            return &text[i + 2..];
        }
    }
    text
}

/// The path of an `edit …`/`write …` entry.
pub fn edited_path(text: &str) -> Option<String> {
    let t = strip_who(text).lines().next()?;
    let rest = t.strip_prefix("edit ").or_else(|| t.strip_prefix("write "))?;
    let path = rest.rsplit_once(" (").map(|(p, _)| p).unwrap_or(rest);
    Some(path.trim().to_string())
}

pub fn totals<'a>(tool_texts: impl Iterator<Item = &'a str>) -> TurnTotals {
    let mut t = TurnTotals::default();
    for text in tool_texts {
        let body = strip_who(text);
        if let Some(p) = edited_path(text) {
            if !t.files.contains(&p) {
                t.files.push(p);
            }
        } else if body.starts_with("$ ") {
            t.commands += 1;
            for line in body.lines().filter_map(|l| l.strip_prefix("→ ")) {
                if let Some(c) = line.strip_prefix("commit ") {
                    t.commits.push(c.split_whitespace().next().unwrap_or("").to_string());
                } else if let Some(p) = line.strip_prefix("push") {
                    t.pushes.push(p.trim().to_string());
                } else if line == "tests passed" {
                    t.tests.push("passed".into());
                } else if line.starts_with("tests failed") {
                    t.tests.push("failed".into());
                    t.failed += 1;
                } else if line.starts_with("exit ") || line.starts_with("failed") || line.starts_with("interrupted") {
                    t.failed += 1;
                }
            }
        } else if body.starts_with("agent ") {
            t.agents += 1;
        } else {
            t.other += 1;
        }
    }
    t
}

impl TurnTotals {
    pub fn is_empty(&self) -> bool {
        *self == TurnTotals::default()
    }

    pub fn sentence(&self) -> String {
        if self.is_empty() {
            return "no file changes or commands".to_string();
        }
        let n = |count: usize, one: &str| format!("{count} {one}{}", if count == 1 { "" } else { "s" });
        let mut parts = Vec::new();
        if !self.files.is_empty() {
            let shown: Vec<&str> = self.files.iter().take(6).map(String::as_str).collect();
            let more = self.files.len().saturating_sub(shown.len());
            parts.push(format!(
                "changed {} ({}{})",
                n(self.files.len(), "file"),
                shown.join(", "),
                if more > 0 {
                    format!(", +{more} more")
                } else {
                    String::new()
                }
            ));
        }
        if self.commands > 0 {
            parts.push(format!(
                "ran {}{}",
                n(self.commands, "command"),
                if self.failed > 0 {
                    format!(" ({} failed)", self.failed)
                } else {
                    String::new()
                }
            ));
        }
        if !self.tests.is_empty() {
            let failed = self.tests.iter().filter(|t| *t == "failed").count();
            parts.push(format!(
                "test runs: {} passed, {failed} failed (last {})",
                self.tests.len() - failed,
                self.tests.last().unwrap()
            ));
        }
        if !self.commits.is_empty() {
            parts.push(format!("committed {}", self.commits.join(", ")));
        }
        if !self.pushes.is_empty() {
            let p: Vec<&str> = self
                .pushes
                .iter()
                .map(String::as_str)
                .filter(|p| !p.is_empty())
                .collect();
            parts.push(if p.is_empty() {
                "pushed".to_string()
            } else {
                format!("pushed {}", p.join(", "))
            });
        }
        if self.agents > 0 {
            parts.push(format!("started {}", n(self.agents, "subagent")));
        }
        if self.other > 0 {
            parts.push(n(self.other, "other tool call"));
        }
        parts.join("; ")
    }
}

pub const TURN_SUMMARY: &str = "turn summary: ";

/// The tool entries of the turn in progress: everything after the last user
/// prompt or turn summary.
pub fn current_turn(entries: &[sessionlog::Entry]) -> &[sessionlog::Entry] {
    let start = entries
        .iter()
        .rposition(|e| e.kind == "user" || (e.kind == "agent" && e.text.starts_with(TURN_SUMMARY)))
        .map(|i| i + 1)
        .unwrap_or(0);
    &entries[start..]
}

fn stop(ctx: &Ctx) -> anyhow::Result<()> {
    let state = ctx.joined()?;
    let (_, entries) = sessionlog::parse(&std::fs::read_to_string(&state.file).unwrap_or_default());
    let turn = current_turn(&entries);
    let t = totals(turn.iter().filter(|e| e.kind == "tool").map(|e| e.text.as_str()));
    let said = str_of(&ctx.payload, "last_assistant_message")
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if t.is_empty() && said.is_none() {
        return Ok(());
    }
    let mut text = format!("{TURN_SUMMARY}{}.", t.sentence());
    if let Some(g) = git_snapshot(&ctx.cwd) {
        text.push_str(&format!("\n{}", g.line()));
    }
    if let Some(s) = said {
        text.push_str(&format!("\nsaid: {}", cut(s, 4000)));
    }
    ctx.log(&state, "agent", &state.meta.actor, &text)?;
    autosync(ctx);
    Ok(())
}

/// `LORE_AUTOSYNC=commit|push`: commit (and push) lore/ behind the hook, so
/// the log survives the machine. Off unless asked for.
fn autosync(ctx: &Ctx) {
    match std::env::var("LORE_AUTOSYNC").as_deref() {
        Ok("commit") => crate::sync::spawn_detached(ctx.root(), false),
        Ok("push") => crate::sync::spawn_detached(ctx.root(), true),
        _ => {}
    }
}

fn session_end(ctx: &Ctx) -> anyhow::Result<()> {
    // A session that never logged anything doesn't get a file for its end.
    let Some(sid) = &ctx.session else { return Ok(()) };
    let known = load_state(sid).is_some() || sessionlog::find_session_file(&ctx.lore_dir, sid).is_some();
    if !known {
        return Ok(());
    }
    let (state, _) = ctx.state()?;
    let mut text = format!(
        "session ended ({})",
        str_of(&ctx.payload, "reason").unwrap_or("unknown")
    );
    if let Some(g) = git_snapshot(&ctx.cwd) {
        text.push_str(&format!("\n{}", g.line()));
    }
    ctx.log(&state, "agent", &state.meta.actor, &text)?;
    autosync(ctx);
    Ok(())
}

fn read_stdin() -> Value {
    use std::io::Read;
    if unsafe { libc::isatty(0) } == 1 {
        return Value::Null;
    }
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    serde_json::from_str(&s).unwrap_or(Value::Null)
}

fn run(event: &str, agent: Option<&str>, payload: Value) -> anyhow::Result<()> {
    let cwd = str_of(&payload, "cwd")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let Some(lore_dir) = find_any_lore_dir(&cwd) else {
        return Ok(());
    };
    let ctx = Ctx {
        session: str_of(&payload, "session_id")
            .map(str::to_string)
            .or_else(|| std::env::var("LORE_SESSION").ok().filter(|s| !s.is_empty())),
        agent: agent
            .map(str::to_string)
            .or_else(|| std::env::var("LORE_AGENT").ok())
            .map(|a| crate::actor::clean(&a))
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "Claude".to_string()),
        payload,
        cwd,
        lore_dir,
    };
    match event {
        "session-start" => session_start(&ctx),
        "user-prompt" => user_prompt(&ctx),
        "post-tool" | "post-tool-failure" => post_tool(&ctx),
        "stop" => stop(&ctx),
        "session-end" => session_end(&ctx),
        other => anyhow::bail!("unknown hook event '{other}' (one of: {})", EVENTS.join(", ")),
    }
}

/// `lore hook <event>`. Always succeeds: a hook that fails must not cost the
/// session anything but a line on stderr.
pub fn cmd_hook(event: &str, agent: Option<&str>, print_context: bool) -> anyhow::Result<()> {
    let payload = read_stdin();
    let context_dir = str_of(&payload, "cwd").map(PathBuf::from).filter(|p| p.is_dir());
    let logging = std::env::var("LORE_LOG").map_or(true, |v| v != "0");
    if logging {
        let ev = event.to_string();
        let ag = agent.map(str::to_string);
        let outcome = std::panic::catch_unwind(move || run(&ev, ag.as_deref(), payload));
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(e)) => eprintln!("lore hook {event}: {e}"),
            Err(_) => eprintln!("lore hook {event}: internal error (logged nothing)"),
        }
    }
    if event == "session-start" && print_context {
        let dir = context_dir.or_else(|| std::env::current_dir().ok());
        let printed = std::panic::catch_unwind(|| match dir {
            Some(d) => crate::profile::print_context(&d, 5, None, Some(crate::profile::HOOK_BUDGET)),
            None => Ok(()),
        });
        if let Ok(Err(e)) = printed {
            eprintln!("lore hook session-start: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn d(v: Value) -> Option<String> {
        describe_tool(&v, Path::new("/repo"), false)
    }

    #[test]
    fn edits_are_a_path_and_line_counts_never_content() {
        let t = d(json!({"tool_name":"Edit","tool_input":{"file_path":"/repo/src/a.rs","old_string":"SECRET_OLD\nx","new_string":"a\nb\nSECRET_NEW"}})).unwrap();
        assert_eq!(t, "edit src/a.rs (+3 -2)");
        let t = d(json!({"tool_name":"Write","tool_input":{"file_path":"/repo/b.md","content":"1\n2\n"},"tool_response":{"filePath":"/repo/b.md","type":"create"}})).unwrap();
        assert_eq!(t, "write b.md (2 lines, new file)");
        let t = d(json!({"tool_name":"MultiEdit","tool_input":{"file_path":"/elsewhere/c.rs","edits":[{"old_string":"a","new_string":"b\nc"},{"old_string":"d","new_string":""}]}})).unwrap();
        assert_eq!(t, "edit /elsewhere/c.rs (+2 -2, 2 edits)");
    }

    #[test]
    fn commands_keep_the_command_and_drop_the_output() {
        let t = d(json!({"tool_name":"Bash","tool_input":{"command":"ls -la"},"tool_response":{"stdout":"OUTPUT BODY","stderr":"","interrupted":false}})).unwrap();
        assert_eq!(t, "$ ls -la");
        let t = d(json!({"hook_event_name":"PostToolUseFailure","tool_name":"Bash","tool_input":{"command":"npm test"},"error":"Exit code 1\n\nError: Cannot find module 'express'\nmore\nlines","is_interrupt":false})).unwrap();
        assert_eq!(
            t,
            "$ npm test\n→ tests failed, exit 1: Error: Cannot find module 'express'"
        );
        let t = d(json!({"tool_name":"Bash","tool_input":{"command":"false"},"tool_response":"Exit code 1"})).unwrap();
        assert_eq!(t, "$ false\n→ exit 1");
        let t = d(json!({"tool_name":"Bash","tool_input":{"command":"sleep 99"},"tool_response":{"stdout":"","stderr":"","interrupted":true}})).unwrap();
        assert_eq!(t, "$ sleep 99\n→ interrupted");
    }

    #[test]
    fn commits_pushes_and_tests_are_named() {
        let t = d(json!({"tool_name":"Bash","tool_input":{"command":"git add -A && git commit -m 'x'"},"tool_response":{"stdout":"[feat/0.2.0 1a2b3c4] LOR-24: actor identity\n 3 files changed","stderr":""}})).unwrap();
        assert_eq!(
            t,
            "$ git add -A && git commit -m 'x'\n→ commit 1a2b3c4 on feat/0.2.0: LOR-24: actor identity"
        );
        let t = d(json!({"tool_name":"Bash","tool_input":{"command":"git push origin main"},"tool_response":{"stdout":"","stderr":"To https://github.com/x/y.git\n   0e47885..62390d4  main -> main\n"}})).unwrap();
        assert_eq!(t, "$ git push origin main\n→ push main -> main @ 62390d4");
        let t = d(json!({"tool_name":"Bash","tool_input":{"command":"git push -u origin x"},"tool_response":{"stdout":"","stderr":" * [new branch]      x -> x\n"}})).unwrap();
        assert_eq!(t, "$ git push -u origin x\n→ push x -> x");
        let t = d(json!({"tool_name":"Bash","tool_input":{"command":"cargo test --all"},"tool_response":{"stdout":"ok","stderr":""}})).unwrap();
        assert_eq!(t, "$ cargo test --all\n→ tests passed");
    }

    #[test]
    fn reads_are_skipped_unless_asked_for() {
        let read = json!({"tool_name":"Read","tool_input":{"file_path":"/repo/src/a.rs"}});
        assert_eq!(d(read.clone()), None);
        assert_eq!(describe_tool(&read, Path::new("/repo"), true).unwrap(), "read src/a.rs");
        assert_eq!(d(json!({"tool_name":"Grep","tool_input":{"pattern":"x"}})), None);
        assert_eq!(d(json!({"tool_name":"mcp__notion__search","tool_input":{}})), None);
        assert_eq!(
            d(json!({"tool_name":"mcp__didit__didit_session_get","tool_input":{}})),
            None
        );
        assert_eq!(
            d(json!({"tool_name":"mcp__notion__create_page","tool_input":{"secret":"x"}})).unwrap(),
            "mcp notion/create_page"
        );
    }

    #[test]
    fn subagents_are_tagged() {
        let t = d(json!({"tool_name":"Edit","agent_type":"Explore","agent_id":"a1","tool_input":{"file_path":"/repo/a","old_string":"","new_string":"x"}})).unwrap();
        assert_eq!(t, "[Explore] edit a (+1 -0)");
        let t = d(json!({"tool_name":"Agent","tool_input":{"subagent_type":"web-fetch","description":"Verify hook payloads","prompt":"long…"}})).unwrap();
        assert_eq!(t, "agent web-fetch: Verify hook payloads");
        assert_eq!(edited_path("[Explore] edit a b.rs (+1 -0)").as_deref(), Some("a b.rs"));
    }

    #[test]
    fn a_turn_adds_up() {
        let t = totals(
            [
                "edit src/a.rs (+3 -2)",
                "edit src/a.rs (+1 -1)",
                "write b.md (2 lines, new file)",
                "$ cargo test\n→ tests failed, exit 101: boom",
                "$ cargo test\n→ tests passed",
                "$ git commit -m x\n→ commit 1a2b3c4 on main: x",
                "$ git push\n→ push main -> main @ 1a2b3c4",
                "agent Explore: look",
            ]
            .into_iter(),
        );
        assert_eq!(
            t.sentence(),
            "changed 2 files (src/a.rs, b.md); ran 4 commands (1 failed); test runs: 1 passed, 1 failed (last passed); committed 1a2b3c4; pushed main -> main @ 1a2b3c4; started 1 subagent"
        );
        assert_eq!(totals(std::iter::empty()).sentence(), "no file changes or commands");
    }

    #[test]
    fn git_status_is_read_in_one_pass() {
        let g = parse_git_status("# branch.oid 0e47885aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n# branch.head feat/x\n# branch.upstream origin/feat/x\n# branch.ab +2 -0\n1 .M N... 100644 100644 100644 a b src/a.rs\n? new.txt\n");
        assert_eq!(g.line(), "git: feat/x @ 0e47885, 2 uncommitted, 2 unpushed");
        let g = parse_git_status("# branch.oid (initial)\n# branch.head main\n");
        assert_eq!(g.line(), "git: main @ (no commits), 0 uncommitted, no upstream");
    }
}
