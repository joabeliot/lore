use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

// ─── Session ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub uid: String,
    pub project: String,
    pub shorthand: String,
    pub description: String,
    pub working_dir: String,
    pub lore_dir: String,
    pub config_file: String,
    pub created_at: NaiveDate,
}

// ─── Config ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub project: String,
    pub session: String,
    pub description: String,
    pub working_dir: String,
    pub lore_dir: String,
    pub ticket: String,
    /// backend | frontend (LOR-9). Absent on legacy projects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Workers for `lore conductor` (LOR-5). Absent until configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conductor: Option<ConductorConfig>,
}

/// `conductor:` in lore/config.yml.
///
/// ```yaml
/// conductor:
///   builder: agy
///   reviewer: codex
///   max_calls: 20
///   workers:
///     agy:   { cmd: "agy --print --print-timeout 1500 \"$(cat {brief})\"", timeout_secs: 1800 }
///     codex: { cmd: "codex exec \"$(cat {brief})\"", timeout_secs: 900 }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConductorConfig {
    pub builder: String,
    pub reviewer: String,
    /// Worker calls (builder + reviewer) allowed in one `conductor run`.
    #[serde(default = "default_max_calls")]
    pub max_calls: u32,
    pub workers: std::collections::BTreeMap<String, WorkerConfig>,
}

fn default_max_calls() -> u32 {
    20
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerConfig {
    /// Run with `sh -c` in the ticket's worktree. Placeholders: {brief},
    /// {worktree}, {ticket}, {verdict}, {attempt}, {role} — also exported as
    /// LORE_BRIEF, LORE_WORKTREE, LORE_TICKET, LORE_VERDICT, LORE_ATTEMPT, LORE_ROLE.
    pub cmd: String,
    #[serde(default = "default_worker_timeout")]
    pub timeout_secs: u64,
    /// The worker can run shell commands; its packet says so. Default no:
    /// headless builders abort on a denied command.
    #[serde(default)]
    pub shell: bool,
}

fn default_worker_timeout() -> u64 {
    1800
}

// ─── Ticket ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ticket {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub context: Vec<String>,
    #[serde(default)]
    pub plan: Option<String>,
    pub status: TicketStatus,
    pub priority: Priority,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub created: String,
    #[serde(default)]
    pub assigned_to: Option<String>,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
    #[serde(default)]
    pub logs: Vec<TicketLog>,

    // ── Gates (ADR 0001 D1). All default, so an old ticket.json still loads
    //    and an old ticket simply has no verify steps, manual items or review.
    /// Commands `lore inspect` runs; `done` needs them green at the current HEAD.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verify: Vec<VerifyStep>,
    /// Criteria only a person can confirm; open ones park the ticket.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual: Vec<ManualItem>,
    /// Globs (relative to the project root) the builder may not change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protect: Vec<String>,
    /// Build attempts used: a "changes" review counts one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub attempts: u32,
    /// Attempts before the ticket is blocked for a human. 0 = default (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_attempts: u32,
    /// sha256 of the protected files when the ticket was started (or when
    /// `protect` was last set) — the builder must leave it unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protect_baseline: Option<String>,
    /// HEAD when the ticket was started: what "changed while it was open" means.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_head: Option<String>,
    /// The latest independent review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

pub const DEFAULT_MAX_ATTEMPTS: u32 = 2;

impl Ticket {
    pub fn max_attempts(&self) -> u32 {
        if self.max_attempts == 0 {
            DEFAULT_MAX_ATTEMPTS
        } else {
            self.max_attempts
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerifyStep {
    pub name: String,
    /// Run with `sh -c`, from `cwd` (relative to the project root).
    pub cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
    #[serde(default)]
    pub expect: Expect,
}

fn default_timeout() -> u64 {
    600
}

/// `pass`: green when it exits 0. `red_then_green`: also has to have been
/// seen failing by an earlier inspect — the test was written before the fix.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Expect {
    #[default]
    Pass,
    RedThenGreen,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ManualItem {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Review {
    pub reviewer: String,
    pub verdict: Verdict,
    pub at: String,
    /// HEAD the review looked at; a later commit makes it stale.
    #[serde(default)]
    pub head: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Approve,
    Changes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TicketLog {
    pub at: String,
    pub event: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum TicketStatus {
    Backlog,
    Todo,
    Inprogress,
    /// Built and approved by a reviewer; waiting for the done gate.
    Review,
    Done,
    /// Needs a human: attempts used up, or open manual items.
    Blocked,
}

impl std::fmt::Display for TicketStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TicketStatus::Backlog => write!(f, "backlog"),
            TicketStatus::Todo => write!(f, "todo"),
            TicketStatus::Inprogress => write!(f, "inprogress"),
            TicketStatus::Review => write!(f, "review"),
            TicketStatus::Done => write!(f, "done"),
            TicketStatus::Blocked => write!(f, "blocked"),
        }
    }
}

impl std::str::FromStr for TicketStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "backlog" => Ok(TicketStatus::Backlog),
            "todo" => Ok(TicketStatus::Todo),
            "inprogress" | "in_progress" | "in-progress" => Ok(TicketStatus::Inprogress),
            "review" => Ok(TicketStatus::Review),
            "done" => Ok(TicketStatus::Done),
            "blocked" => Ok(TicketStatus::Blocked),
            _ => Err(format!(
                "Invalid status: {}. Expected: backlog, todo, inprogress, review, done, blocked",
                s
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum Priority {
    #[serde(rename = "P0")]
    P0,
    #[serde(rename = "P1")]
    P1,
    #[serde(rename = "P2")]
    P2,
    #[serde(rename = "P3")]
    P3,
}

impl std::fmt::Display for Priority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Priority::P0 => write!(f, "P0"),
            Priority::P1 => write!(f, "P1"),
            Priority::P2 => write!(f, "P2"),
            Priority::P3 => write!(f, "P3"),
        }
    }
}

impl std::str::FromStr for Priority {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_uppercase().as_str() {
            "P0" => Ok(Priority::P0),
            "P1" => Ok(Priority::P1),
            "P2" => Ok(Priority::P2),
            "P3" => Ok(Priority::P3),
            _ => Err(format!("Invalid priority: {}. Expected: P0, P1, P2, P3", s)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TicketFile {
    pub shorthand: String,
    pub tickets: Vec<Ticket>,
    pub counter: u32,
}

// ─── LoreDir (the structure inside a project's lore/) ───────────────────────

#[derive(Debug, Clone)]
pub struct LoreDir {
    pub path: String,
}

impl LoreDir {
    pub fn new(base: &str) -> Self {
        Self { path: base.to_string() }
    }

    pub fn config_path(&self) -> String {
        format!("{}/config.yml", self.path)
    }

    pub fn workspace_path(&self) -> String {
        format!("{}/workspace", self.path)
    }

    pub fn ticket_path(&self) -> String {
        format!("{}/workspace/ticket.json", self.path)
    }

    /// Create the lore directory structure
    pub fn create_structure(&self) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.path)?;
        std::fs::create_dir_all(self.workspace_path())?;
        Ok(())
    }
}

// ─── Helpers ────────────────────────────────────────────────────────────────

/// Session cache: maps prefix -> Session
pub type SessionMap = HashMap<String, Session>;

/// Load all sessions from ~/.lore/sessions/
pub fn load_all_sessions() -> anyhow::Result<SessionMap> {
    let sessions_dir = format!("{}/.lore/sessions", std::env::var("HOME").unwrap_or_default());
    let mut map = HashMap::new();

    let dir = match std::fs::read_dir(&sessions_dir) {
        Ok(d) => d,
        Err(_) => return Ok(map),
    };

    for entry in dir {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "yml") {
            let content = std::fs::read_to_string(&path)?;
            if let Ok(session) = serde_yaml::from_str::<Session>(&content) {
                map.insert(session.uid.clone(), session);
            }
        }
    }
    Ok(map)
}

/// Find a session by UUID or prefix. Returns the matching session.
pub fn find_session(sessions: &SessionMap, input: &str) -> anyhow::Result<String> {
    // Direct match
    if sessions.contains_key(input) {
        return Ok(input.to_string());
    }

    // Prefix match
    let matches: Vec<&String> = sessions.keys().filter(|k| k.starts_with(input)).collect();

    if matches.len() == 1 {
        return Ok(matches[0].clone());
    } else if matches.len() > 1 {
        let mut msg = format!("Multiple sessions match prefix '{}':", input);
        for m in &matches {
            let s = &sessions[*m];
            msg.push_str(&format!("\n  {}  {} ({})", m, s.project, s.description));
        }
        anyhow::bail!(msg);
    }

    anyhow::bail!("No session found matching '{}'", input)
}

/// Read and parse a lore/config.yml.
pub fn read_config(config_path: &str) -> anyhow::Result<Config> {
    let content = std::fs::read_to_string(config_path)?;
    Ok(serde_yaml::from_str(&content)?)
}

/// The shorthand ticket ids are minted with. `ticket.json` is the source of
/// truth — it travels with the repo — and the session's copy is only a
/// fallback for a project that has no ticket file yet. A session attached on
/// another machine can carry an empty shorthand; trusting it minted ids like
/// `-24`.
pub fn effective_shorthand(session_shorthand: &str, ticket_file: &TicketFile) -> String {
    if ticket_file.shorthand.is_empty() {
        session_shorthand.to_string()
    } else {
        ticket_file.shorthand.clone()
    }
}

/// The shorthand a ticket file's ids already use, when it doesn't say — the
/// part before the last `-` of an id like `FML-12`. Empty when there are no
/// tickets to read it from.
pub fn shorthand_from_ids(ticket_file: &TicketFile) -> String {
    ticket_file
        .tickets
        .iter()
        .find_map(|t| t.id.rsplit_once('-').map(|(prefix, _)| prefix.to_string()))
        .unwrap_or_default()
}

/// Load ticket file, creating default if missing
pub fn load_ticket_file(ticket_path: &str, shorthand: &str) -> anyhow::Result<TicketFile> {
    match std::fs::read_to_string(ticket_path) {
        Ok(content) => {
            let tf: TicketFile = serde_json::from_str(&content)?;
            Ok(tf)
        }
        Err(_) => {
            let tf = TicketFile {
                shorthand: shorthand.to_string(),
                tickets: Vec::new(),
                counter: 1,
            };
            Ok(tf)
        }
    }
}
