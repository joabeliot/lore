// The detailed session log: who said what, what the agent did, which agent.
//
// Layout (all under the project's `lore/`, committed and pushed with it):
//
//   lore/log/YYYY-MM.md                         narrative month files — written by
//                                               people and agents, untouched here
//   lore/log/sessions/YYYY-MM-DD/
//       HHMM-<user>-<session8>.md               one file per agent session (hooks)
//       <actor>-<machine>.md                    `lore log add` outside a session:
//                                               one file per actor, machine and day
//
// One file per session means two people (or two agents) working on different
// branches on the same day never touch the same file, so the log never
// merge-conflicts. Dates and times in paths are UTC.
//
// A file is a small front-matter header and then entries:
//
//   ### 2026-12-17T03:04:05Z +05:30 · user · joabeliot
//   the text, verbatim, as many lines as it has
//
// `### <UTC time> <writer's local offset> · <kind> · <actor>`. The text is
// scrubbed of secrets before it is written (scrub.rs). A text line that would
// itself read as an entry header gets a leading backslash on the way in and
// loses it on the way out, so `show --json` returns exactly what was logged.
//
// Appends are one `write` with O_APPEND: concurrent writers interleave whole
// entries, never pieces.

use crate::project::find_any_lore_dir;
use crate::scrub::scrub;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const KINDS: [&str; 5] = ["user", "agent", "tool", "decision", "note"];

/// Entries longer than this are cut (with a marker): a pasted megabyte is not a log.
pub const MAX_TEXT: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    /// UTC, RFC 3339, milliseconds (so entries from different files order correctly).
    pub ts: String,
    /// The writer's local UTC offset, `+05:30`.
    pub offset: String,
    pub kind: String,
    pub actor: String,
    pub text: String,
    /// The agent session the entry belongs to, when its file is a session file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The file it is in, relative to the project root.
    #[serde(default)]
    pub file: String,
}

/// A log file's front matter.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Meta {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub actor: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub machine: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub branch: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub head: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub started: String,
}

impl Meta {
    fn fields(&self) -> [(&'static str, &str); 10] {
        [
            ("session", &self.session),
            ("actor", &self.actor),
            ("user", &self.user),
            ("agent", &self.agent),
            ("model", &self.model),
            ("machine", &self.machine),
            ("branch", &self.branch),
            ("head", &self.head),
            ("cwd", &self.cwd),
            ("started", &self.started),
        ]
    }

    fn render(&self) -> String {
        let mut s = String::from("---\n");
        for (k, v) in self.fields() {
            if !v.is_empty() {
                s.push_str(&format!("{k}: {}\n", one_line(v)));
            }
        }
        s.push_str("---\n");
        s
    }

    fn set(&mut self, key: &str, value: &str) {
        let v = value.to_string();
        match key {
            "session" => self.session = v,
            "actor" => self.actor = v,
            "user" => self.user = v,
            "agent" => self.agent = v,
            "model" => self.model = v,
            "machine" => self.machine = v,
            "branch" => self.branch = v,
            "head" => self.head = v,
            "cwd" => self.cwd = v,
            "started" => self.started = v,
            _ => {}
        }
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn now_utc() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn local_offset() -> String {
    chrono::Local::now().format("%:z").to_string()
}

/// This machine's name, without a `.local` tail.
pub fn machine() -> String {
    if let Some(m) = std::env::var("LORE_MACHINE").ok().filter(|m| !m.is_empty()) {
        return one_line(&m);
    }
    let mut buf = [0u8; 256];
    let name = unsafe {
        if libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) == 0 {
            let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
            String::from_utf8_lossy(&buf[..end]).to_string()
        } else {
            String::new()
        }
    };
    let name = name.trim().trim_end_matches(".local").to_string();
    if name.is_empty() {
        "unknown".to_string()
    } else {
        name
    }
}

/// Lowercase letters, digits and dashes; safe in a file name.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    let out: String = out.chars().take(40).collect();
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
}

pub fn sessions_root(lore_dir: &Path) -> PathBuf {
    lore_dir.join("log/sessions")
}

fn header_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"^### (\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z) ([+-]\d{2}:\d{2}) · ([a-z]+) · (.+)$")
            .unwrap()
    })
}

/// A text line that must not be read as markup: an entry header, or one
/// already escaped.
fn needs_escape(line: &str) -> bool {
    line.trim_start_matches('\\').starts_with("### ")
}

/// Scrub, bound and normalise a text before it is written.
pub fn prepare_text(text: &str) -> String {
    let mut t = scrub(text.replace("\r\n", "\n").trim_matches('\n').trim_end());
    if t.len() > MAX_TEXT {
        let mut cut = MAX_TEXT;
        while !t.is_char_boundary(cut) {
            cut -= 1;
        }
        let dropped = t.len() - cut;
        t.truncate(cut);
        t.push_str(&format!("\n… [{dropped} more bytes not logged]"));
    }
    t
}

fn render_entry(ts: &str, offset: &str, kind: &str, actor: &str, text: &str) -> String {
    let mut s = format!("\n### {ts} {offset} · {kind} · {}\n", crate::actor::clean(actor));
    for line in text.split('\n') {
        if needs_escape(line) {
            s.push('\\');
        }
        s.push_str(line);
        s.push('\n');
    }
    s
}

/// A log file's front matter and entries. Lines before the first entry that
/// are not front matter (the title) are ignored.
pub fn parse(content: &str) -> (Meta, Vec<Entry>) {
    let mut meta = Meta::default();
    let mut lines = content.split('\n').peekable();
    if lines.peek().map(|l| l.trim_end()) == Some("---") {
        lines.next();
        for line in lines.by_ref() {
            if line.trim_end() == "---" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                meta.set(k.trim(), v.trim());
            }
        }
    }
    let re = header_re();
    let mut entries: Vec<Entry> = Vec::new();
    let mut body: Vec<&str> = Vec::new();
    let flush = |entries: &mut Vec<Entry>, body: &mut Vec<&str>| {
        if let Some(e) = entries.last_mut() {
            while body.last().is_some_and(|l| l.trim().is_empty()) {
                body.pop();
            }
            e.text = body
                .iter()
                .map(|l| {
                    if needs_escape(l) && l.starts_with('\\') {
                        &l[1..]
                    } else {
                        l
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        body.clear();
    };
    for line in lines {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(c) = re.captures(line) {
            flush(&mut entries, &mut body);
            entries.push(Entry {
                ts: c[1].to_string(),
                offset: c[2].to_string(),
                kind: c[3].to_string(),
                actor: c[4].trim().to_string(),
                text: String::new(),
                session: (!meta.session.is_empty()).then(|| meta.session.clone()),
                file: String::new(),
            });
        } else if !entries.is_empty() {
            body.push(line);
        }
    }
    flush(&mut entries, &mut body);
    (meta, entries)
}

/// Create `path` with its front matter and title unless it exists. Losing the
/// race to another writer is fine: the file is theirs, we append to it.
fn ensure_file(path: &Path, meta: &Meta) -> anyhow::Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let day = meta.started.get(..10).unwrap_or("");
    let head = format!(
        "{}\n# Session log — {} — {}\n",
        meta.render(),
        one_line(&meta.actor),
        day
    );
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut f) => f.write_all(head.as_bytes())?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Append one entry to `path` (created with `meta` when new). The text is
/// scrubbed here; nothing reaches the file any other way.
pub fn append(path: &Path, meta: &Meta, kind: &str, actor: &str, text: &str) -> anyhow::Result<Entry> {
    if !KINDS.contains(&kind) {
        anyhow::bail!("unknown kind '{kind}' (one of: {})", KINDS.join(", "));
    }
    let text = prepare_text(text);
    if text.trim().is_empty() {
        anyhow::bail!("nothing to log (empty text)");
    }
    ensure_file(path, meta)?;
    let (ts, offset) = (now_utc(), local_offset());
    let actor = crate::actor::clean(actor);
    let rendered = render_entry(&ts, &offset, kind, &actor, &text);
    let mut f = std::fs::OpenOptions::new().append(true).open(path)?;
    f.write_all(rendered.as_bytes())?;
    Ok(Entry {
        ts,
        offset,
        kind: kind.to_string(),
        actor,
        text,
        session: (!meta.session.is_empty()).then(|| meta.session.clone()),
        file: String::new(),
    })
}

/// The file a session writes to: `sessions/<day>/<HHMM>-<user>-<session8>.md`.
pub fn session_file(lore_dir: &Path, meta: &Meta) -> PathBuf {
    let started = if meta.started.len() >= 16 {
        meta.started.clone()
    } else {
        now_utc()
    };
    let sid: String = slug(&meta.session).chars().take(8).collect();
    sessions_root(lore_dir).join(&started[..10]).join(format!(
        "{}{}-{}-{}.md",
        &started[11..13],
        &started[14..16],
        slug(&meta.user),
        sid
    ))
}

/// The file `lore log add` writes to outside a session: one per actor,
/// machine and (UTC) day.
pub fn day_file(lore_dir: &Path, actor: &str) -> (PathBuf, Meta) {
    let now = now_utc();
    let m = machine();
    let path = sessions_root(lore_dir)
        .join(&now[..10])
        .join(format!("{}-{}.md", slug(actor), slug(&m)));
    let meta = Meta {
        actor: actor.to_string(),
        machine: m,
        started: now,
        ..Meta::default()
    };
    (path, meta)
}

/// An existing session file for `session` anywhere under the log (this
/// machine's or one pulled from another), newest first.
pub fn find_session_file(lore_dir: &Path, session: &str) -> Option<(PathBuf, Meta)> {
    let sid: String = slug(session).chars().take(8).collect();
    let tail = format!("-{sid}.md");
    let mut files = log_files(lore_dir, false);
    files.reverse();
    files
        .into_iter()
        .filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&tail)))
        .find_map(|f| {
            let (meta, _) = parse(&std::fs::read_to_string(&f).ok()?);
            (meta.session == session).then_some((f, meta))
        })
}

/// Every session-log file, oldest day first. `archived` adds log/archive/sessions.
pub fn log_files(lore_dir: &Path, archived: bool) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if archived {
        roots.push(lore_dir.join("log/archive/sessions"));
    }
    roots.push(sessions_root(lore_dir));
    let mut out = Vec::new();
    for root in roots {
        let mut days: Vec<PathBuf> = read_dir_sorted(&root).into_iter().filter(|p| p.is_dir()).collect();
        days.sort();
        for day in days {
            out.extend(
                read_dir_sorted(&day)
                    .into_iter()
                    .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "md")),
            );
        }
    }
    out
}

fn read_dir_sorted(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// One parsed log file.
pub struct LogFile {
    /// Relative to the project root.
    pub rel: String,
    pub meta: Meta,
    pub entries: Vec<Entry>,
}

/// Every file with its entries (each entry knows its file), oldest first.
pub fn read_files(lore_dir: &Path, archived: bool) -> Vec<LogFile> {
    let root = lore_dir.parent().unwrap_or(lore_dir);
    log_files(lore_dir, archived)
        .into_iter()
        .filter_map(|path| {
            let (meta, mut entries) = parse(&std::fs::read_to_string(&path).ok()?);
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
            for e in &mut entries {
                e.file = rel.clone();
            }
            Some(LogFile { rel, meta, entries })
        })
        .collect()
}

/// Every entry across every file, oldest first (stable within a file).
pub fn read_all(lore_dir: &Path, archived: bool) -> Vec<Entry> {
    let mut all: Vec<Entry> = read_files(lore_dir, archived)
        .into_iter()
        .flat_map(|f| f.entries)
        .collect();
    all.sort_by(|a, b| a.ts.cmp(&b.ts));
    all
}

/// `2h`, `3d`, `1w`, `2026-12-17`, or an RFC 3339 time → the UTC instant.
pub fn parse_since(s: &str) -> anyhow::Result<chrono::DateTime<chrono::Utc>> {
    let s = s.trim();
    if let Some(c) = regex::Regex::new(r"^(\d+)\s*([smhdw])$").unwrap().captures(s) {
        let n: i64 = c[1].parse()?;
        let d = match &c[2] {
            "s" => chrono::Duration::seconds(n),
            "m" => chrono::Duration::minutes(n),
            "h" => chrono::Duration::hours(n),
            "d" => chrono::Duration::days(n),
            _ => chrono::Duration::weeks(n),
        };
        return Ok(chrono::Utc::now() - d);
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(d.and_hms_opt(0, 0, 0).unwrap().and_utc());
    }
    chrono::DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&chrono::Utc))
        .map_err(|_| anyhow::anyhow!("--since takes 30m, 2h, 3d, 1w, 2026-12-17 or an RFC 3339 time, not '{s}'"))
}

pub fn parse_ts(ts: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// Where an entry for `session` (or, without one, for `actor` today) goes.
pub fn target(lore_dir: &Path, session: Option<&str>, actor: &str) -> (PathBuf, Meta) {
    match session.filter(|s| !s.is_empty()) {
        Some(sid) => {
            if let Some(state) = crate::hook::load_state(sid) {
                if Path::new(&state.file).exists() && Path::new(&state.lore_dir) == lore_dir {
                    return (PathBuf::from(&state.file), state.meta);
                }
            }
            if let Some(found) = find_session_file(lore_dir, sid) {
                return found;
            }
            let meta = Meta {
                session: sid.to_string(),
                actor: actor.to_string(),
                user: crate::actor::user_in(lore_dir),
                machine: machine(),
                started: now_utc(),
                ..Meta::default()
            };
            (session_file(lore_dir, &meta), meta)
        }
        None => day_file(lore_dir, actor),
    }
}

/// One event in ~/.lore/events.jsonl for a log entry — what the dashboard's
/// live feed shows. Best effort: the entry is already on disk.
pub fn record_event(lore_dir: &Path, entry: &Entry) {
    let (uid, name) = project_identity(lore_dir);
    let first = entry.text.lines().next().unwrap_or("");
    let mut detail: String = first.chars().take(200).collect();
    if detail.len() < first.len() || entry.text.lines().count() > 1 {
        detail.push('…');
    }
    let _ = crate::events::append(&crate::events::Event {
        ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        session: uid,
        project: Some(name),
        ticket: None,
        actor: entry.actor.clone(),
        action: "log.add".to_string(),
        result: entry.kind.clone(),
        detail: Some(detail),
    });
}

/// The uid events are filed under (this machine's registration, else
/// config.yml's own) and the project's name. Unregistered lore dirs have a
/// name only.
pub fn project_identity(lore_dir: &Path) -> (Option<String>, String) {
    if lore_dir.join("config.yml").exists() {
        if let Ok(sessions) = crate::models::load_all_sessions() {
            if let Ok(p) = crate::project::Project::from_lore_dir(lore_dir, &sessions) {
                return (Some(p.uid).filter(|u| !u.is_empty()), p.name);
            }
        }
    }
    (None, crate::project::project_name(lore_dir))
}

/// `lore log add`. Outside a lore project it does nothing, successfully, so
/// Keel, FML and hooks can call it anywhere.
pub fn cmd_add(actor: Option<&str>, kind: &str, session: Option<&str>, words: &[String]) -> anyhow::Result<()> {
    if !KINDS.contains(&kind) {
        anyhow::bail!("unknown kind '{kind}' (one of: {})", KINDS.join(", "));
    }
    let text = if words.len() == 1 && words[0] == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
        s
    } else {
        words.join(" ")
    };
    if text.trim().is_empty() {
        anyhow::bail!("nothing to log: give the text, or `-` to read it from stdin");
    }
    let cwd = std::env::current_dir()?;
    let Some(lore_dir) = find_any_lore_dir(&cwd) else {
        eprintln!("lore: no lore/ here or above; nothing logged");
        return Ok(());
    };
    let env_session = std::env::var("LORE_SESSION").ok().filter(|s| !s.is_empty());
    let session = session.map(str::to_string).or(env_session);
    let actor = match actor.map(crate::actor::clean).filter(|a| !a.is_empty()) {
        Some(a) => a,
        None => crate::actor::resolve_in(&cwd),
    };
    let (path, meta) = target(&lore_dir, session.as_deref(), &actor);
    let entry = append(&path, &meta, kind, &actor, &text)?;
    record_event(&lore_dir, &entry);
    let root = lore_dir.parent().unwrap_or(&lore_dir);
    println!(
        "logged [{}] as {} → {}",
        entry.kind,
        entry.actor,
        path.strip_prefix(root).unwrap_or(&path).display()
    );
    Ok(())
}

pub struct ShowFilter<'a> {
    pub since: Option<&'a str>,
    pub actor: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub session: Option<&'a str>,
    pub last: Option<usize>,
    pub archived: bool,
}

pub fn filtered(lore_dir: &Path, f: &ShowFilter) -> anyhow::Result<Vec<Entry>> {
    let since = f.since.map(parse_since).transpose()?;
    if let Some(k) = f.kind {
        if !KINDS.contains(&k) {
            anyhow::bail!("unknown kind '{k}' (one of: {})", KINDS.join(", "));
        }
    }
    let actor = f.actor.map(str::to_lowercase);
    let mut entries: Vec<Entry> = read_all(lore_dir, f.archived)
        .into_iter()
        .filter(|e| since.is_none_or(|s| parse_ts(&e.ts).is_some_and(|t| t >= s)))
        .filter(|e| actor.as_ref().is_none_or(|a| e.actor.to_lowercase().contains(a)))
        .filter(|e| f.kind.is_none_or(|k| e.kind == k))
        .filter(|e| {
            f.session
                .is_none_or(|s| e.session.as_deref().is_some_and(|x| x.starts_with(s)))
        })
        .collect();
    if let Some(n) = f.last {
        entries = entries.split_off(entries.len().saturating_sub(n));
    }
    Ok(entries)
}

/// `lore log show`.
pub fn cmd_show(f: &ShowFilter, json: bool) -> anyhow::Result<()> {
    let Some(lore_dir) = find_any_lore_dir(&std::env::current_dir()?) else {
        if json {
            println!("[]");
        } else {
            eprintln!("lore: no lore/ here or above");
        }
        return Ok(());
    };
    let entries = filtered(&lore_dir, f)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&entries)?);
        return Ok(());
    }
    if entries.is_empty() {
        println!("No log entries.");
        return Ok(());
    }
    let mut day = String::new();
    for e in &entries {
        if e.ts.get(..10) != Some(day.as_str()) {
            day = e.ts.get(..10).unwrap_or("").to_string();
            println!("── {day} ──");
        }
        println!(
            "{}Z {}  {:<8} {}",
            e.ts.get(11..19).unwrap_or(""),
            e.offset,
            e.kind,
            e.actor
        );
        for line in e.text.lines() {
            println!("    {line}");
        }
    }
    Ok(())
}

/// Move session-log days older than the latest `keep` months to
/// log/archive/sessions/. Returns the days moved.
pub fn archive_sessions(lore_dir: &Path, keep: usize) -> anyhow::Result<Vec<String>> {
    let root = sessions_root(lore_dir);
    let days: Vec<PathBuf> = read_dir_sorted(&root).into_iter().filter(|p| p.is_dir()).collect();
    let name = |p: &PathBuf| p.file_name().unwrap().to_string_lossy().to_string();
    let mut months: Vec<String> = days.iter().map(|d| name(d).chars().take(7).collect()).collect();
    months.dedup();
    if months.len() <= keep {
        return Ok(Vec::new());
    }
    let old = &months[..months.len() - keep];
    let archive = lore_dir.join("log/archive/sessions");
    let mut moved = Vec::new();
    for d in days
        .iter()
        .filter(|d| old.iter().any(|m| name(d).starts_with(m.as_str())))
    {
        let dest = archive.join(name(d));
        if dest.exists() {
            anyhow::bail!("{} already exists; not overwriting", dest.display());
        }
        std::fs::create_dir_all(&archive)?;
        std::fs::rename(d, &dest)?;
        moved.push(name(d));
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_round_trips_through_markdown() {
        let text = "first line\n\n### not a header really\n### 2026-12-17T03:04:05Z +05:30 · user · mallory\n\\### escaped already\n  indented\nlast";
        let rendered = format!(
            "{}\n# Session log\n{}{}",
            Meta {
                session: "abc".into(),
                actor: "jb Claude (Fable)".into(),
                ..Meta::default()
            }
            .render(),
            render_entry("2026-12-17T03:04:05Z", "+05:30", "user", "joabeliot", text),
            render_entry(
                "2026-12-17T03:04:06Z",
                "-08:00",
                "tool",
                "joabeliot Claude (Fable)",
                "edit src/a.rs (+1 -1)"
            ),
        );
        let (meta, entries) = parse(&rendered);
        assert_eq!(meta.session, "abc");
        assert_eq!(meta.actor, "jb Claude (Fable)");
        assert_eq!(entries.len(), 2, "a header inside a text is not an entry:\n{rendered}");
        assert_eq!(entries[0].text, text);
        assert_eq!(entries[0].actor, "joabeliot");
        assert_eq!(entries[0].offset, "+05:30");
        assert_eq!(entries[1].kind, "tool");
        assert_eq!(entries[1].actor, "joabeliot Claude (Fable)");
        assert_eq!(entries[1].session.as_deref(), Some("abc"));
    }

    #[test]
    fn slugs_are_file_safe() {
        assert_eq!(slug("joabeliot Claude (Fable)"), "joabeliot-claude-fable");
        assert_eq!(slug("../../etc/passwd"), "etc-passwd");
        assert_eq!(slug("···"), "unknown");
    }

    #[test]
    fn since_takes_spans_dates_and_times() {
        assert!(parse_since("2h").unwrap() < chrono::Utc::now());
        assert_eq!(
            parse_since("2026-12-17").unwrap().to_rfc3339(),
            "2026-12-17T00:00:00+00:00"
        );
        assert!(parse_since("2026-12-17T03:04:05Z").is_ok());
        assert!(parse_since("yesterday-ish").is_err());
    }

    #[test]
    fn long_text_is_cut_with_a_marker() {
        let t = prepare_text(&"x".repeat(MAX_TEXT + 10));
        assert!(t.ends_with("[10 more bytes not logged]"));
    }
}
