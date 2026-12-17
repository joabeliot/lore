// Which project a command acts on (LOR-13, LOR-7 cross-machine).
//
// Before: every command needed a session on *this* machine, either named as
// an argument or found through `config.yml`'s `session:` uuid — which only
// exists on the machine that created the project. On any other clone
// `lore ticket list` said "No session found", and the paths came from the
// committed config.yml, i.e. from the other machine.
//
// Now a project is found like git finds a repo: walk up from the cwd to the
// nearest `lore/config.yml`. Paths are always derived from where that file
// actually is. A session registered on this machine is used when one points
// at the same lore dir, but isn't required. An explicit session (uuid or
// prefix) still works and still wins.

use crate::models::{find_session, load_all_sessions, read_config, Config, Session, SessionMap};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Project {
    /// The session uuid when registered here; otherwise the project's own
    /// uuid from config.yml.
    pub uid: String,
    /// This machine's registration, if any.
    pub session: Option<Session>,
    pub name: String,
    pub description: String,
    /// The session's copy of the shorthand — only a fallback; ticket.json's
    /// own shorthand wins (see `effective_shorthand`).
    pub shorthand: String,
    /// The working directory (the folder that contains `lore/`).
    pub root: String,
    pub lore_dir: String,
    pub config_file: String,
    pub ticket_path: String,
}

impl Project {
    /// Resolve `--session`/positional input, else the cwd. Notes the project
    /// on the event draft.
    pub fn resolve(arg: Option<&str>) -> anyhow::Result<Project> {
        let p = Self::resolve_quietly(arg)?;
        crate::events::note_project(&p.uid, &p.name);
        Ok(p)
    }

    fn resolve_quietly(arg: Option<&str>) -> anyhow::Result<Project> {
        let sessions = load_all_sessions()?;
        let cwd_lore = find_lore_dir(&std::env::current_dir()?);
        match arg {
            Some(input) => match find_session(&sessions, input) {
                Ok(uid) => Project::from_session(&sessions[&uid]),
                Err(e) => {
                    // Not registered here, but it's the project we're standing
                    // in (CLAUDE.md files name the uuid prefix): use that.
                    if let Some(lore) = cwd_lore {
                        let p = Project::from_lore_dir(&lore, &sessions)?;
                        let project_uid = read_config(&p.config_file).map(|c| c.session).unwrap_or_default();
                        if project_uid.starts_with(input) || p.uid.starts_with(input) {
                            return Ok(p);
                        }
                    }
                    Err(e)
                }
            },
            None => match cwd_lore {
                Some(lore) => Project::from_lore_dir(&lore, &sessions),
                None => anyhow::bail!(
                    "Not inside a lore project (no lore/config.yml here or above). \
                     Run from the project, or pass a session uuid/prefix."
                ),
            },
        }
    }

    pub fn from_session(s: &Session) -> anyhow::Result<Project> {
        // The config file's real location beats whatever paths were recorded.
        let lore_dir = Path::new(&s.config_file)
            .parent()
            .filter(|d| d.exists())
            .map(|d| d.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(&s.lore_dir));
        let config = read_config(&lore_dir.join("config.yml").to_string_lossy()).ok();
        Ok(Project {
            uid: s.uid.clone(),
            session: Some(s.clone()),
            name: s.project.clone(),
            description: s.description.clone(),
            shorthand: s.shorthand.clone(),
            root: parent_str(&lore_dir).unwrap_or_else(|| s.working_dir.clone()),
            ticket_path: ticket_path_for(&lore_dir, config.as_ref()),
            config_file: lore_dir.join("config.yml").to_string_lossy().to_string(),
            lore_dir: lore_dir.to_string_lossy().to_string(),
        })
    }

    pub fn from_lore_dir(lore_dir: &Path, sessions: &SessionMap) -> anyhow::Result<Project> {
        let config_file = lore_dir.join("config.yml");
        let config = read_config(&config_file.to_string_lossy())?;
        let here = canonical(lore_dir);
        // A session registered here for this checkout: same lore dir. Prefer
        // the one config.yml names, if there are several.
        let mut matches: Vec<&Session> = sessions
            .values()
            .filter(|s| {
                let d = Path::new(&s.config_file).parent().map(canonical);
                d.as_ref() == Some(&here) || canonical(Path::new(&s.lore_dir)) == here
            })
            .collect();
        matches.sort_by_key(|s| (s.uid != config.session, s.uid.clone()));
        let session = matches.first().map(|s| (*s).clone());
        Ok(Project {
            uid: session
                .as_ref()
                .map(|s| s.uid.clone())
                .unwrap_or_else(|| config.session.clone()),
            name: config.project.clone(),
            description: config.description.clone(),
            shorthand: session.as_ref().map(|s| s.shorthand.clone()).unwrap_or_default(),
            root: parent_str(lore_dir).unwrap_or_default(),
            lore_dir: lore_dir.to_string_lossy().to_string(),
            ticket_path: ticket_path_for(lore_dir, Some(&config)),
            config_file: config_file.to_string_lossy().to_string(),
            session,
        })
    }

    /// The registered session, or an error saying how to register one.
    pub fn require_session(&self) -> anyhow::Result<&Session> {
        self.session.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "'{}' isn't registered on this machine. Register it with: lore session attach --wrk-dir {}",
                self.name,
                self.root
            )
        })
    }
}

/// The ticket file that belongs beside a config.yml, wherever it was written.
pub fn ticket_path_beside(config_file: &str) -> String {
    let lore_dir = Path::new(config_file).parent().unwrap_or(Path::new("."));
    ticket_path_for(lore_dir, read_config(config_file).ok().as_ref())
}

/// The nearest `<dir>/lore/config.yml` at or above `start`, as the lore dir.
pub fn find_lore_dir(start: &Path) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        let lore = d.join("lore");
        if lore.join("config.yml").exists() {
            return Some(lore);
        }
        dir = d.parent();
    }
    None
}

/// `<lore>/workspace/ticket.json` — unless it's missing and config.yml names
/// a ticket file that does exist (a hand-moved legacy layout).
fn ticket_path_for(lore_dir: &Path, config: Option<&Config>) -> String {
    let derived = lore_dir.join("workspace/ticket.json");
    if !derived.exists() {
        if let Some(c) = config {
            if !c.ticket.is_empty()
                && Path::new(&c.ticket).exists()
                && canonical(Path::new(&c.ticket)).starts_with(canonical(lore_dir))
            {
                return c.ticket.clone();
            }
        }
    }
    derived.to_string_lossy().to_string()
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn parent_str(p: &Path) -> Option<String> {
    p.parent().map(|d| d.to_string_lossy().to_string())
}

/// Files that make a folder named `lore` a lore dir, with or without a
/// `config.yml` (service repos carry only INDEX/GUARDRAILS/CONTEXT).
const LORE_MARKERS: [&str; 5] = ["config.yml", "INDEX.md", "GUARDRAILS.md", "STATE.md", "CONTEXT.md"];

pub fn is_lore_dir(dir: &Path) -> bool {
    dir.is_dir() && LORE_MARKERS.iter().any(|m| dir.join(m).is_file())
}

/// The nearest `<dir>/lore` at or above `start` that is a lore dir — registered
/// with `lore create` or not. What the log, hooks, takeover and status use:
/// they need a place to read and write, not a ticket file.
pub fn find_any_lore_dir(start: &Path) -> Option<PathBuf> {
    let mut dir = Some(start);
    while let Some(d) = dir {
        let lore = d.join("lore");
        if is_lore_dir(&lore) {
            return Some(lore);
        }
        dir = d.parent();
    }
    None
}

/// What to call the project at `lore_dir`: config.yml's name, else the folder.
pub fn project_name(lore_dir: &Path) -> String {
    read_config(&lore_dir.join("config.yml").to_string_lossy())
        .map(|c| c.project)
        .ok()
        .filter(|n| !n.is_empty())
        .or_else(|| {
            lore_dir
                .parent()
                .and_then(|p| std::fs::canonicalize(p).ok().or_else(|| Some(p.to_path_buf())))
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        })
        .unwrap_or_else(|| "project".to_string())
}
