use crate::models::*;
use crate::proc::run_cmd;
use crate::store::{atomic_write, update_tickets};
use chrono::Local;
use std::io::Read;
use std::path::Path;

// ─── Global data dir helpers ────────────────────────────────────────────────

fn lore_home() -> String {
    format!("{}/.lore", std::env::var("HOME").unwrap_or_default())
}

fn sessions_dir() -> String {
    format!("{}/.lore/sessions", std::env::var("HOME").unwrap_or_default())
}

fn ensure_global_dirs() -> anyhow::Result<()> {
    std::fs::create_dir_all(lore_home())?;
    std::fs::create_dir_all(sessions_dir())?;
    Ok(())
}

// ─── Helper: make a log entry ──────────────────────────────────────────────

fn make_log(event: &str, detail: Option<&str>) -> TicketLog {
    TicketLog {
        at: chrono::Utc::now().to_rfc3339(),
        event: event.to_string(),
        detail: detail.map(|s| s.to_string()),
    }
}

// ─── Resolve session: try --session, then cwd config ────────────────────────

pub fn resolve_session(session_arg: Option<&str>) -> anyhow::Result<String> {
    let sessions = load_all_sessions()?;

    match session_arg {
        Some(input) => find_session(&sessions, input),
        None => {
            // Try cwd/parent config
            match find_config_from_cwd() {
                Some(config_path) => {
                    let uid = read_config_session(&config_path)?;
                    find_session(&sessions, &uid)
                }
                None => {
                    anyhow::bail!(
                        "No session specified. Use --session <UUID|prefix> or run from a project directory with lore/config.yml"
                    )
                }
            }
        }
    }
}

// ─── Parse comma-separated list ────────────────────────────────────────────

fn parse_csv(s: Option<&str>) -> Vec<String> {
    match s {
        Some(v) if !v.is_empty() => v
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

// ─── Change one ticket under the ticket-file lock ──────────────────────────

fn with_ticket<T>(
    config: &Config,
    shorthand: &str,
    uid: &str,
    ticket_id: &str,
    f: impl FnOnce(&mut Ticket) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    update_tickets(&config.ticket, shorthand, |ticket_file| {
        let ticket = ticket_file
            .tickets
            .iter_mut()
            .find(|t| t.id == ticket_id)
            .ok_or_else(|| anyhow::anyhow!("Ticket '{}' not found in session {}", ticket_id, uid))?;
        f(ticket)
    })
}

// ─── create project ─────────────────────────────────────────────────────────

pub fn cmd_create_project(
    unzip: Option<String>,
    name: &str,
    description: &str,
    wrk_dir: &str,
    shorthand: &str,
) -> anyhow::Result<()> {
    ensure_global_dirs()?;

    let lore_dir_path = format!("{}/lore", wrk_dir.trim_end_matches('/'));
    let lore_dir = LoreDir::new(&lore_dir_path);

    // Never on top of an existing project (LOR-18): this used to write a fresh,
    // empty ticket.json over the real one.
    if Path::new(&lore_dir.config_path()).exists() {
        anyhow::bail!(
            "{} already has a lore project (lore/config.yml exists). Nothing was changed.\n\
             To use it on this machine: lore session attach --wrk-dir {}",
            wrk_dir,
            wrk_dir
        );
    }
    // A ticket file without a config is kept; its shorthand must agree.
    let existing_tickets = Path::new(&lore_dir.ticket_path()).exists();
    if existing_tickets {
        let tf = load_ticket_file(&lore_dir.ticket_path(), "")?;
        let theirs = if tf.shorthand.is_empty() {
            shorthand_from_ids(&tf)
        } else {
            tf.shorthand.clone()
        };
        if !theirs.is_empty() && theirs != shorthand {
            anyhow::bail!(
                "{} already holds {} ticket(s) with shorthand {}; re-run with --shorthand {} to keep them. Nothing was changed.",
                lore_dir.ticket_path(),
                tf.tickets.len(),
                theirs,
                theirs
            );
        }
    }

    if let Some(zip_path) = unzip {
        // Unzip an existing project structure; -n never overwrites a file
        // that's already there.
        lore_dir.create_structure()?;
        let status = std::process::Command::new("unzip")
            .arg("-n")
            .arg(&zip_path)
            .arg("-d")
            .arg(lore_dir.workspace_path())
            .status();
        match status {
            Ok(s) if s.success() => {}
            Ok(s) => anyhow::bail!("unzip failed with exit code: {}", s),
            Err(e) => anyhow::bail!("Failed to run unzip: {}", e),
        }
    } else {
        lore_dir.create_structure()?;
    }

    let uid = uuid::Uuid::new_v4().to_string();
    let today = Local::now().date_naive();

    let config = Config {
        project: name.to_string(),
        session: uid.clone(),
        description: description.to_string(),
        working_dir: wrk_dir.to_string(),
        lore_dir: lore_dir_path.clone(),
        ticket: lore_dir.ticket_path(),
    };

    let config_yaml = serde_yaml::to_string(&config)?;
    atomic_write(lore_dir.config_path(), config_yaml.as_bytes())?;

    let session = Session {
        uid: uid.clone(),
        project: name.to_string(),
        shorthand: shorthand.to_string(),
        description: description.to_string(),
        working_dir: wrk_dir.to_string(),
        lore_dir: lore_dir_path.clone(),
        config_file: lore_dir.config_path(),
        created_at: today,
    };

    let session_yaml = serde_yaml::to_string(&session)?;
    let session_file = format!("{}/{}.yml", sessions_dir(), uid);
    atomic_write(&session_file, session_yaml.as_bytes())?;

    // An empty ticket.json, unless one is already there.
    if existing_tickets {
        update_tickets(&lore_dir.ticket_path(), shorthand, |tf| {
            if tf.shorthand.is_empty() {
                tf.shorthand = shorthand.to_string();
            }
            Ok(())
        })?;
    } else {
        let ticket_file = TicketFile {
            shorthand: shorthand.to_string(),
            tickets: Vec::new(),
            counter: 1,
        };
        crate::store::save_ticket_file(&lore_dir.ticket_path(), &ticket_file)?;
    }

    println!("Created project '{}' in {}", name, wrk_dir);
    if existing_tickets {
        println!("Kept the existing tickets in {}", lore_dir.ticket_path());
    }
    println!("Session UUID: {}", uid);
    println!("Shorthand: {}", shorthand);

    Ok(())
}

// ─── recall ─────────────────────────────────────────────────────────────────

pub fn cmd_recall(input: &str, json_output: bool) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;
    let uid = find_session(&sessions, input)?;
    let session = &sessions[&uid];

    if json_output {
        println!("{}", serde_json::to_string_pretty(session)?);
    } else {
        println!("Session: {}", uid);
        println!("  Project:     {}", session.project);
        println!("  Shorthand:   {}", session.shorthand);
        println!("  Description: {}", session.description);
        println!("  Working Dir: {}", session.working_dir);
        println!("  Lore Dir:    {}", session.lore_dir);
        println!("  Config:      {}", session.config_file);
        println!("  Created:     {}", session.created_at);
    }
    Ok(())
}

// ─── takeme ─────────────────────────────────────────────────────────────────

pub fn cmd_takeme(input: Option<&str>) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;

    let Some(input) = input else {
        if sessions.is_empty() {
            println!("No sessions found.");
            return Ok(());
        }
        let mut sorted: Vec<_> = sessions.values().collect();
        sorted.sort_by(|a, b| a.shorthand.cmp(&b.shorthand));
        let max_short = sorted
            .iter()
            .map(|s| s.shorthand.len())
            .max()
            .unwrap_or(0)
            .max("shorthand".len());
        let max_name = sorted
            .iter()
            .map(|s| s.project.len())
            .max()
            .unwrap_or(0)
            .max("project".len());
        println!("Sessions:\n");
        println!(
            "  {:<width_s$}  {:<width_n$}  prefix",
            "shorthand",
            "project",
            width_s = max_short,
            width_n = max_name
        );
        println!("  {}  {}  --------", "-".repeat(max_short), "-".repeat(max_name));
        for s in sorted {
            println!(
                "  {:<width_s$}  {:<width_n$}  {}",
                s.shorthand,
                s.project,
                &s.uid[..8],
                width_s = max_short,
                width_n = max_name
            );
        }
        return Ok(());
    };

    // Try UUID prefix first, then fall back to shorthand (case-insensitive)
    let uid = if let Ok(uid) = find_session(&sessions, input) {
        uid
    } else {
        let input_lower = input.to_lowercase();
        let matches: Vec<&String> = sessions
            .values()
            .filter(|s| s.shorthand.to_lowercase() == input_lower || s.project.to_lowercase() == input_lower)
            .map(|s| &s.uid)
            .collect();

        match matches.len() {
            0 => anyhow::bail!("No session found matching '{}'", input),
            1 => matches[0].clone(),
            _ => {
                let mut msg = format!("Multiple sessions match '{}'. Use a UUID prefix to be specific:", input);
                for uid in &matches {
                    let s = &sessions[*uid];
                    msg.push_str(&format!("\n  {}  {} [{}]", &uid[..8], s.project, s.shorthand));
                }
                anyhow::bail!(msg);
            }
        }
    };

    let session = &sessions[&uid];
    println!("{}", session.working_dir);
    Ok(())
}

// ─── list projects ──────────────────────────────────────────────────────────

pub fn cmd_list_projects() -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;

    if sessions.is_empty() {
        println!("No projects found.");
        return Ok(());
    }

    println!("Projects:");
    let mut sorted: Vec<_> = sessions.iter().collect();
    sorted.sort_by_key(|a| a.1.created_at);

    for (uid, session) in &sorted {
        println!(
            "  {}  {} ({})  [{}]",
            uid, session.project, session.description, session.shorthand
        );
    }
    Ok(())
}

// ─── delete project ─────────────────────────────────────────────────────────

/// Unregister a project from this machine. Its lore/ stays where it is — the
/// docs always said so, and it used to be deleted outright (LOR-18). With
/// `purge`, lore/ moves to ~/.lore/trash/ once the project name is confirmed.
pub fn cmd_delete_project(input: &str, purge: bool, confirm: Option<&str>) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;
    let uid = find_session(&sessions, input)?;
    let session = &sessions[&uid];

    let mut trashed: Option<std::path::PathBuf> = None;
    if purge && Path::new(&session.lore_dir).exists() {
        let typed = match confirm {
            Some(c) => c.to_string(),
            None if std::io::IsTerminal::is_terminal(&std::io::stdin()) => {
                eprint!(
                    "This moves {} to ~/.lore/trash/. Type the project name ({}) to confirm: ",
                    session.lore_dir, session.project
                );
                let mut line = String::new();
                std::io::stdin().read_line(&mut line)?;
                line.trim().to_string()
            }
            None => anyhow::bail!(
                "--purge moves {} to the trash; confirm with --confirm {:?}. Nothing was changed.",
                session.lore_dir,
                session.project
            ),
        };
        if typed != session.project {
            anyhow::bail!(
                "'{}' is not the project name ({}). Nothing was changed.",
                typed,
                session.project
            );
        }
        let trash = format!("{}/trash", lore_home());
        std::fs::create_dir_all(&trash)?;
        let dest = Path::new(&trash).join(format!(
            "{}-{}-{}",
            session.project,
            &uid[..8],
            chrono::Utc::now().format("%Y%m%dT%H%M%SZ")
        ));
        move_dir(Path::new(&session.lore_dir), &dest)?;
        trashed = Some(dest);
    }

    let session_file = format!("{}/{}.yml", sessions_dir(), uid);
    std::fs::remove_file(&session_file)?;

    println!("Unregistered project '{}' ({}) from this machine", session.project, uid);
    match trashed {
        Some(dest) => println!("Moved {} to {}", session.lore_dir, dest.display()),
        None => println!("Kept {} — the project's lore files are untouched", session.lore_dir),
    }
    Ok(())
}

/// rename, falling back to copy + remove across filesystems.
fn move_dir(from: &Path, to: &Path) -> anyhow::Result<()> {
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let status = std::process::Command::new("cp").arg("-R").arg(from).arg(to).status()?;
    if !status.success() {
        anyhow::bail!(
            "could not copy {} to {}; nothing was removed",
            from.display(),
            to.display()
        );
    }
    std::fs::remove_dir_all(from)?;
    Ok(())
}

// ─── ticket add ─────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)] // one parameter per CLI flag
pub fn cmd_ticket_add(
    session_arg: Option<&str>,
    name: &str,
    description: Option<&str>,
    status: Option<&str>,
    source: Option<&str>,
    priority: Option<&str>,
    tags: Option<&str>,
    context: Option<&str>,
) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let uid = resolve_session(session_arg)?;
    let sessions = load_all_sessions()?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    let today = Local::now().date_naive().to_string();

    let status_val: TicketStatus = match status {
        Some(s) => s.parse().map_err(|e: String| anyhow::anyhow!(e))?,
        None => TicketStatus::Backlog,
    };

    let priority_val: Priority = match priority {
        Some(p) => p.parse().map_err(|e: String| anyhow::anyhow!(e))?,
        None => Priority::P2,
    };

    let tags_vec = parse_csv(tags);
    let context_vec = parse_csv(context);

    // Read, number and write under one lock, so parallel adds can't mint the
    // same id or drop each other's ticket (F4).
    let ticket_id = update_tickets(&config.ticket, &session.shorthand, |ticket_file| {
        let shorthand = effective_shorthand(&session.shorthand, ticket_file);
        if shorthand.is_empty() {
            anyhow::bail!(
                "no ticket shorthand for this project — set one with `lore edit project {} --shorthand <CODE>`",
                &uid[..8]
            );
        }
        if ticket_file.shorthand.is_empty() {
            ticket_file.shorthand = shorthand.clone();
        }
        let ticket_id = format!("{}-{}", shorthand, ticket_file.counter);
        let log_entry = make_log("created", Some(&ticket_id));

        let ticket = Ticket {
            id: ticket_id.clone(),
            name: name.to_string(),
            description: description.unwrap_or("").to_string(),
            context: context_vec,
            plan: None,
            status: status_val,
            priority: priority_val,
            tags: tags_vec,
            source: source.unwrap_or("Agent").to_string(),
            created: today,
            assigned_to: None,
            started_at: None,
            completed_at: None,
            logs: vec![log_entry],
        };

        ticket_file.tickets.push(ticket);
        ticket_file.counter += 1;
        Ok(ticket_id)
    })?;

    println!("Created ticket {} in session {}", ticket_id, uid);
    Ok(())
}

// ─── ticket list ────────────────────────────────────────────────────────────

pub fn cmd_ticket_list(
    session_arg: Option<&str>,
    status_filter: Option<&str>,
    priority_filter: Option<&str>,
) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let uid = resolve_session(session_arg)?;
    let sessions = load_all_sessions()?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    let mut ticket_file = load_ticket_file(&config.ticket, &session.shorthand)?;

    // Filter
    if let Some(status_str) = status_filter {
        let status_filter_val: TicketStatus = status_str.parse().map_err(|e: String| anyhow::anyhow!(e))?;
        ticket_file.tickets.retain(|t| t.status == status_filter_val);
    }
    if let Some(priority_str) = priority_filter {
        let priority_filter_val: Priority = priority_str.parse().map_err(|e: String| anyhow::anyhow!(e))?;
        ticket_file.tickets.retain(|t| t.priority == priority_filter_val);
    }

    if ticket_file.tickets.is_empty() {
        println!("No tickets found in session {}", uid);
        return Ok(());
    }

    println!("Tickets in session {} ({}):", uid, session.project);
    for t in &ticket_file.tickets {
        let assigned = t.assigned_to.as_deref().unwrap_or("-");
        println!(
            "  {}  [{}] [{}] {}  (assigned: {})",
            t.id, t.status, t.priority, t.name, assigned
        );
    }
    Ok(())
}

// ─── ticket show ────────────────────────────────────────────────────────────

pub fn cmd_ticket_show(session_arg: Option<&str>, ticket_id: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let uid = resolve_session(session_arg)?;
    let sessions = load_all_sessions()?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    let ticket_file = load_ticket_file(&config.ticket, &session.shorthand)?;

    let ticket = ticket_file
        .tickets
        .iter()
        .find(|t| t.id == ticket_id)
        .ok_or_else(|| anyhow::anyhow!("Ticket '{}' not found in session {}", ticket_id, uid))?;

    println!("Ticket: {}", ticket.id);
    println!("  Name:        {}", ticket.name);
    println!("  Description: {}", ticket.description);
    if !ticket.context.is_empty() {
        println!("  Context:     {}", ticket.context.join(", "));
    }
    println!("  Status:      {}", ticket.status);
    println!("  Priority:    {}", ticket.priority);
    println!("  Tags:        {}", ticket.tags.join(", "));
    println!("  Source:      {}", ticket.source);
    println!("  Created:     {}", ticket.created);
    if let Some(ref a) = ticket.assigned_to {
        println!("  Assigned To: {}", a);
    }
    if let Some(ref s) = ticket.started_at {
        println!("  Started At:  {}", s);
    }
    if let Some(ref c) = ticket.completed_at {
        println!("  Completed At: {}", c);
    }
    if !ticket.logs.is_empty() {
        println!("  Logs:");
        for log in &ticket.logs {
            let detail = log.detail.as_deref().unwrap_or("");
            println!("    [{}] {} {}", log.at, log.event, detail);
        }
    }

    Ok(())
}

// ─── ticket schedule ────────────────────────────────────────────────────────

pub fn cmd_ticket_schedule(session_arg: Option<&str>, ticket_id: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let uid = resolve_session(session_arg)?;
    let sessions = load_all_sessions()?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    with_ticket(&config, &session.shorthand, &uid, ticket_id, |ticket| {
        ticket.status = TicketStatus::Todo;
        ticket.logs.push(make_log("scheduled", None));
        Ok(())
    })?;

    println!("Scheduled ticket {} (status -> todo)", ticket_id);
    Ok(())
}

// ─── ticket start ───────────────────────────────────────────────────────────

pub fn cmd_ticket_start(session_arg: Option<&str>, ticket_id: &str, agent: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let uid = resolve_session(session_arg)?;
    let sessions = load_all_sessions()?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    let today = Local::now().date_naive().to_string();

    with_ticket(&config, &session.shorthand, &uid, ticket_id, |ticket| {
        ticket.status = TicketStatus::Inprogress;
        ticket.assigned_to = Some(agent.to_string());
        ticket.started_at = Some(today.clone());
        ticket.logs.push(make_log("started", Some(agent)));
        Ok(())
    })?;

    println!(
        "Started ticket {} (assigned to {}, status -> inprogress)",
        ticket_id, agent
    );
    Ok(())
}

// ─── ticket done ────────────────────────────────────────────────────────────

pub fn cmd_ticket_done(session_arg: Option<&str>, ticket_id: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let uid = resolve_session(session_arg)?;
    let sessions = load_all_sessions()?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    let today = Local::now().date_naive().to_string();

    with_ticket(&config, &session.shorthand, &uid, ticket_id, |ticket| {
        ticket.status = TicketStatus::Done;
        ticket.completed_at = Some(today);
        ticket.logs.push(make_log("completed", None));
        Ok(())
    })?;

    println!("Completed ticket {}", ticket_id);
    Ok(())
}

// ─── ticket edit ────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)] // one parameter per CLI flag
pub fn cmd_ticket_edit(
    session_arg: Option<&str>,
    ticket_id: &str,
    name: Option<&str>,
    description: Option<&str>,
    priority: Option<&str>,
    tags: Option<&str>,
    status: Option<&str>,
    context: Option<&str>,
) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let uid = resolve_session(session_arg)?;
    let sessions = load_all_sessions()?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    with_ticket(&config, &session.shorthand, &uid, ticket_id, |ticket| {
        if let Some(n) = name {
            ticket.name = n.to_string();
        }
        if let Some(d) = description {
            ticket.description = d.to_string();
        }
        if let Some(p) = priority {
            ticket.priority = p.parse().map_err(|e: String| anyhow::anyhow!(e))?;
        }
        if let Some(t) = tags {
            ticket.tags = t.split(',').map(|s| s.trim().to_string()).collect();
        }
        if let Some(s) = status {
            ticket.status = s.parse().map_err(|e: String| anyhow::anyhow!(e))?;
        }
        if let Some(c) = context {
            let new_context: Vec<String> = c
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            // Log each context file that is new
            for ctx in &new_context {
                if !ticket.context.contains(ctx) {
                    ticket.logs.push(make_log("context_added", Some(ctx)));
                }
            }
            ticket.context = new_context;
        }
        Ok(())
    })?;

    println!("Updated ticket {}", ticket_id);
    Ok(())
}

// ─── session close ──────────────────────────────────────────────────────────

pub fn cmd_session_close(input: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;
    let uid = find_session(&sessions, input)?;
    let session = &sessions[&uid];

    let session_file = format!("{}/{}.yml", sessions_dir(), uid);
    std::fs::remove_file(&session_file)?;

    println!("Closed session {} ({})", uid, session.project);
    Ok(())
}

// ─── session status ─────────────────────────────────────────────────────────

pub fn cmd_session_status(input: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;
    let uid = find_session(&sessions, input)?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    let ticket_file = load_ticket_file(&config.ticket, &session.shorthand)?;

    let total = ticket_file.tickets.len();
    let backlog = ticket_file
        .tickets
        .iter()
        .filter(|t| t.status == TicketStatus::Backlog)
        .count();
    let todo = ticket_file
        .tickets
        .iter()
        .filter(|t| t.status == TicketStatus::Todo)
        .count();
    let inprogress = ticket_file
        .tickets
        .iter()
        .filter(|t| t.status == TicketStatus::Inprogress)
        .count();
    let done = ticket_file
        .tickets
        .iter()
        .filter(|t| t.status == TicketStatus::Done)
        .count();

    println!("Session: {} ({})", uid, session.project);
    println!("  Description: {}", session.description);
    println!("  Shorthand:   {}", session.shorthand);
    println!("  Created:     {}", session.created_at);
    println!("  Tickets:");
    println!("    Total:      {}", total);
    println!("    Backlog:    {}", backlog);
    println!("    Todo:       {}", todo);
    println!("    In Progress: {}", inprogress);
    println!("    Done:       {}", done);

    Ok(())
}

// ─── inspect ────────────────────────────────────────────────────────────────

pub fn cmd_inspect(input: &str, ticket_id: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;
    let uid = find_session(&sessions, input)?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    let ticket_file = load_ticket_file(&config.ticket, &session.shorthand)?;

    let ticket = ticket_file
        .tickets
        .iter()
        .find(|t| t.id == ticket_id)
        .ok_or_else(|| anyhow::anyhow!("Ticket '{}' not found in session {}", ticket_id, uid))?;

    let lore_dir = &session.lore_dir;
    let working_dir = &session.working_dir;
    let mut all_ok = true;

    // Header
    println!("🔍 Inspecting {} in project '{}'", ticket.id, session.project);
    println!("   Working dir: {}", working_dir);
    println!();

    // ── Context files ──────────────────────────────────────────────────
    println!("📄 Context files:");
    if ticket.context.is_empty() {
        println!("   (no context files set)");
    } else {
        for ctx_path in &ticket.context {
            let full_path = format!("{}/{}", lore_dir, ctx_path);
            if Path::new(&full_path).exists() {
                println!("   ✅ {}", ctx_path);
            } else {
                println!("   ❌ {} (NOT FOUND)", ctx_path);
                all_ok = false;
            }
        }
    }
    println!();

    // ── Working directory exists? ──────────────────────────────────────
    let wrk_exists = Path::new(working_dir).exists();
    if !wrk_exists {
        println!("🏗️  Working directory:");
        println!("   ❌ Working directory does not exist: {}", working_dir);
        all_ok = false;
        println!();
    }

    // ── Git status ─────────────────────────────────────────────────────
    if wrk_exists {
        println!("📦 Git status:");
        let git_dir = format!("{}/.git", working_dir);
        if Path::new(&git_dir).exists() {
            println!("   ✅ Git repo detected");

            // Check for uncommitted changes
            let output = run_cmd(working_dir, "git", &["status", "--porcelain"], None);
            match output {
                Ok(out) => {
                    let lines: Vec<&str> = out.lines().filter(|l| !l.is_empty()).collect();
                    if !lines.is_empty() {
                        println!("   ⚠️  Uncommitted changes: {} file(s)", lines.len());
                    } else {
                        println!("   ✅ Working tree clean");
                    }
                }
                Err(e) => {
                    println!("   ❌ Failed to check git status: {}", e.trim());
                    all_ok = false;
                }
            }
        } else {
            println!("   ❌ Not a git repository (no .git directory found)");
            all_ok = false;
        }
        println!();

        // ── Build check ────────────────────────────────────────────────
        println!("🏗️  Build check:");
        let cargo_toml = format!("{}/Cargo.toml", working_dir);
        let package_json = format!("{}/package.json", working_dir);

        if Path::new(&cargo_toml).exists() {
            // Rust project
            // cargo build
            let build_result = run_cmd(working_dir, "cargo", &["build"], Some(120));
            match build_result {
                Ok(_out) => {
                    println!("   ✅ cargo build passed");
                    // cargo test
                    let test_result = run_cmd(working_dir, "cargo", &["test"], Some(120));
                    match test_result {
                        Ok(test_out) => {
                            // Extract test summary line
                            let summary = extract_test_summary(&test_out);
                            println!("   ✅ cargo test passed{}", summary);
                        }
                        Err(test_err) => {
                            println!("   ❌ cargo test failed:");
                            for line in test_err.lines().take(20) {
                                println!("      {}", line);
                            }
                            all_ok = false;
                        }
                    }
                }
                Err(build_err) => {
                    println!("   ❌ cargo build failed:");
                    for line in build_err.lines().take(20) {
                        println!("      {}", line);
                    }
                    all_ok = false;
                }
            }
        } else if Path::new(&package_json).exists() {
            // Node project
            let build_result = run_cmd(working_dir, "npm", &["run", "build"], Some(120));
            match build_result {
                Ok(_out) => {
                    println!("   ✅ npm run build passed");
                }
                Err(build_err) => {
                    println!("   ❌ npm run build failed:");
                    for line in build_err.lines().take(20) {
                        println!("      {}", line);
                    }
                    all_ok = false;
                }
            }

            // npm test
            let test_result = run_cmd(working_dir, "npm", &["test"], Some(120));
            match test_result {
                Ok(_) => {
                    println!("   ✅ npm test passed");
                }
                Err(test_err) => {
                    println!("   ❌ npm test failed:");
                    for line in test_err.lines().take(20) {
                        println!("      {}", line);
                    }
                    all_ok = false;
                }
            }
        } else {
            println!("   ℹ️  No build system detected, skipping compilation check.");
        }
        println!();
    }

    if all_ok {
        println!("✅ All checks passed.");
        Ok(())
    } else {
        println!("❌ Some checks failed.");
        std::process::exit(1);
    }
}

// ─── version ─────────────────────────────────────────────────────────────────

pub fn cmd_version() -> anyhow::Result<()> {
    println!("lore {}", env!("CARGO_PKG_VERSION"));
    Ok(())
}

// ─── session attach ──────────────────────────────────────────────────────────

pub fn cmd_session_attach(wrk_dir: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;

    let config_path = format!("{}/lore/config.yml", wrk_dir.trim_end_matches('/'));
    let config_file_path = Path::new(&config_path);

    if !config_file_path.exists() {
        eprintln!("Error: No lore/config.yml found in {}", wrk_dir);
        std::process::exit(1);
    }

    let content = std::fs::read_to_string(config_file_path)?;
    let config: Config = serde_yaml::from_str(&content)?;

    let uid = uuid::Uuid::new_v4().to_string();
    let today = chrono::Local::now().date_naive();

    let wrk = wrk_dir.trim_end_matches('/');
    let lore_dir_path = format!("{}/lore", wrk);

    // config.yml travels with the repo, so its paths are whichever machine
    // last wrote it. Attaching *here* means they must point here — otherwise
    // every ticket command reads (or silently creates) a ticket.json that
    // isn't this checkout's. Same rewrite `edit project --wrk-dir` does.
    let ticket_path = format!("{}/workspace/ticket.json", lore_dir_path);

    // The shorthand comes from the project's own ticket file — it was always
    // meant to ("will be read from ticket.json"), but nothing read it, so an
    // attached session minted ids like `-24`.
    let ticket_file = load_ticket_file(&ticket_path, "")?;
    let shorthand = if ticket_file.shorthand.is_empty() {
        shorthand_from_ids(&ticket_file)
    } else {
        ticket_file.shorthand.clone()
    };
    if shorthand.is_empty() {
        eprintln!(
            "Warning: no ticket shorthand found in {} — set one with `lore edit project {} --shorthand <CODE>` before adding tickets",
            ticket_path,
            &uid[..8]
        );
    }

    let session = Session {
        uid: uid.clone(),
        project: config.project.clone(),
        shorthand,
        description: config.description.clone(),
        working_dir: wrk.to_string(),
        lore_dir: lore_dir_path.clone(),
        config_file: config_path.clone(),
        created_at: today,
    };

    // Save session file
    let session_yaml = serde_yaml::to_string(&session)?;
    let session_file = format!("{}/{}.yml", sessions_dir(), uid);
    std::fs::create_dir_all(sessions_dir())?;
    atomic_write(&session_file, session_yaml.as_bytes())?;

    // Update config.yml's session field, and its paths to this checkout
    let mut updated_config = config;
    updated_config.session = uid.clone();
    updated_config.working_dir = wrk.to_string();
    updated_config.lore_dir = lore_dir_path.clone();
    updated_config.ticket = ticket_path;
    let config_yaml = serde_yaml::to_string(&updated_config)?;
    atomic_write(&config_path, config_yaml.as_bytes())?;

    println!(
        "Attached session {} to project '{}' in {}",
        uid, updated_config.project, wrk
    );
    Ok(())
}

// ─── session log ─────────────────────────────────────────────────────────────

pub fn cmd_session_log(input: &str, message: &str) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;
    let uid = find_session(&sessions, input)?;
    let session = &sessions[&uid];

    let config_content = std::fs::read_to_string(&session.config_file)?;
    let config: Config = serde_yaml::from_str(&config_content)?;
    let logged = update_tickets(&config.ticket, &session.shorthand, |ticket_file| {
        if ticket_file.tickets.is_empty() {
            return Ok(None);
        }

        // Find active ticket: first "inprogress", else last one
        let target_idx = ticket_file
            .tickets
            .iter()
            .position(|t| t.status == TicketStatus::Inprogress)
            .unwrap_or(ticket_file.tickets.len() - 1);

        let log_entry = TicketLog {
            at: chrono::Utc::now().to_rfc3339(),
            event: "log".to_string(),
            detail: Some(message.to_string()),
        };

        ticket_file.tickets[target_idx].logs.push(log_entry);
        Ok(Some(ticket_file.tickets[target_idx].id.clone()))
    })?;

    match logged {
        Some(id) => println!("Logged to ticket {} in session {}", id, uid),
        None => eprintln!("Warning: No tickets found in session {}. Log not recorded.", uid),
    }
    Ok(())
}

// ─── edit project ────────────────────────────────────────────────────────────

pub fn cmd_edit_project(
    input: &str,
    name: Option<&str>,
    description: Option<&str>,
    shorthand: Option<&str>,
    wrk_dir: Option<&str>,
) -> anyhow::Result<()> {
    ensure_global_dirs()?;
    let sessions = load_all_sessions()?;
    let uid = find_session(&sessions, input)?;
    let session = &sessions[&uid];

    let mut changes: Vec<String> = Vec::new();

    // Read config.yml
    let config_content = std::fs::read_to_string(&session.config_file)?;
    let mut config: Config = serde_yaml::from_str(&config_content)?;
    let ticket_path_before = config.ticket.clone();

    // Update session YAML fields
    if let Some(n) = name {
        changes.push(format!("name: '{}' -> '{}'", session.project, n));
    }
    if let Some(d) = description {
        changes.push(format!("description: '{}' -> '{}'", session.description, d));
    }
    if let Some(s) = shorthand {
        changes.push(format!("shorthand: '{}' -> '{}'", session.shorthand, s));
    }
    if let Some(w) = wrk_dir {
        changes.push(format!("working_dir: '{}' -> '{}'", session.working_dir, w));
    }

    // 1. Read current session, apply changes
    let session_path = format!("{}/{}.yml", sessions_dir(), uid);
    let session_content = std::fs::read_to_string(&session_path)?;
    let mut sess: Session = serde_yaml::from_str(&session_content)?;

    if let Some(n) = name {
        sess.project = n.to_string();
        config.project = n.to_string();
    }
    if let Some(d) = description {
        sess.description = d.to_string();
        config.description = d.to_string();
    }
    if let Some(s) = shorthand {
        sess.shorthand = s.to_string();
    }
    if let Some(w) = wrk_dir {
        let wrk = w.trim_end_matches('/');
        sess.working_dir = wrk.to_string();
        config.working_dir = wrk.to_string();
        let new_lore_dir = format!("{}/lore", wrk);
        sess.lore_dir = new_lore_dir.clone();
        config.lore_dir = new_lore_dir;
        let new_ticket_path = format!("{}/lore/workspace/ticket.json", wrk);
        config.ticket = new_ticket_path;
        let new_config_path = format!("{}/lore/config.yml", wrk);
        sess.config_file = new_config_path;
    }

    // If shorthand changed, rename all ticket IDs — under the ticket lock, at
    // the ticket file's current path (before a --wrk-dir move rewrites it).
    if let Some(new_shorthand) = shorthand {
        update_tickets(&ticket_path_before, &session.shorthand, |ticket_file| {
            // What the ids actually use: the ticket file's shorthand, not a
            // possibly-empty session copy.
            let old_shorthand = match effective_shorthand(&session.shorthand, ticket_file) {
                s if s.is_empty() => shorthand_from_ids(ticket_file),
                s => s,
            };
            ticket_file.shorthand = new_shorthand.to_string();
            let old_prefix = &old_shorthand;
            let new_prefix = new_shorthand;

            for ticket in &mut ticket_file.tickets {
                // Only an id that is exactly `<old>-<number>` is renamed. A bare
                // `starts_with(old)` matched every id when `old` was empty and
                // prepended the new prefix to all of them (`FML-1` → `FMLFML-1`).
                // An id minted with an empty shorthand (`-24`) is renamed too.
                let Some((prefix, num)) = ticket.id.rsplit_once('-') else {
                    continue;
                };
                let numeric = !num.is_empty() && num.chars().all(|c| c.is_ascii_digit());
                if numeric && (prefix == old_prefix.as_str() || prefix.is_empty()) {
                    ticket.id = format!("{}-{}", new_prefix, num);
                }
            }
            Ok(())
        })?;
    }

    // Write updated session YAML
    let updated_session_yaml = serde_yaml::to_string(&sess)?;
    atomic_write(&session_path, updated_session_yaml.as_bytes())?;

    // Write updated config.yml
    let updated_config_yaml = serde_yaml::to_string(&config)?;
    atomic_write(&sess.config_file, updated_config_yaml.as_bytes())?;

    println!("Updated project '{}':", sess.project);
    for c in &changes {
        println!("  - {}", c);
    }

    Ok(())
}

// ─── update ──────────────────────────────────────────────────────────────────

pub fn cmd_update() -> anyhow::Result<()> {
    let update_url = std::env::var("LORE_UPDATE_URL");

    match update_url {
        Ok(url) => {
            if url.is_empty() {
                eprintln!("Error: LORE_UPDATE_URL is set but empty.");
                std::process::exit(1);
            }

            let current_exe = std::env::current_exe()
                .map_err(|e| anyhow::anyhow!("Failed to determine current binary path: {}", e))?;

            println!("Downloading update from {} ...", url);

            // Use ureq to download
            let response = ureq::get(&url)
                .call()
                .map_err(|e| anyhow::anyhow!("Failed to download update: {}", e))?;

            let mut body: Vec<u8> = Vec::new();
            response
                .into_reader()
                .read_to_end(&mut body)
                .map_err(|e| anyhow::anyhow!("Failed to read downloaded data: {}", e))?;

            // Replace current binary
            std::fs::write(&current_exe, &body).map_err(|e| anyhow::anyhow!("Failed to write new binary: {}", e))?;

            // Make executable
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let perms = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(&current_exe, perms)
                    .map_err(|e| anyhow::anyhow!("Failed to set executable permissions: {}", e))?;
            }

            println!("Successfully updated lore binary at {:?}", current_exe);
            Ok(())
        }
        Err(_) => {
            println!("Update not configured yet. Set LORE_UPDATE_URL env var or update source.");
            Ok(())
        }
    }
}

/// Extract test summary line from cargo test output (e.g., "test result: ok. 3 passed; 0 failed; ...")
fn extract_test_summary(output: &str) -> String {
    for line in output.lines() {
        if line.starts_with("test result:") {
            // Trim "test result: " prefix and any ";" artifacts
            let summary = line.trim().trim_start_matches("test result:").trim();
            return format!(" ({})", summary);
        }
    }
    String::new()
}
