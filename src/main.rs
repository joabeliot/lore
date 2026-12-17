mod actor;
mod commands;
mod conductor;
mod contracts;
mod dashboard;
mod dashboard_api;
mod doctor;
mod events;
mod gate;
mod hook;
mod inspect;
mod models;
mod packet;
mod proc;
mod profile;
mod project;
mod scrub;
mod sessionlog;
mod store;
mod sync;
mod takeover;
mod ticket_gate;
mod tools;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "lore", about = "Lore - Project session and ticket management", version)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)] // parsed once per process
enum Commands {
    /// Show version information
    Version,
    /// Create a new project
    Create {
        #[command(subcommand)]
        create_cmd: CreateCommands,
    },
    /// Recall project session info
    Recall {
        /// UUID or prefix (default: the project you're in)
        input: Option<String>,
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
    /// List projects
    List {
        #[command(subcommand)]
        list_cmd: ListCommands,
    },
    /// Delete a project
    Delete {
        #[command(subcommand)]
        delete_cmd: DeleteCommands,
    },
    /// Manage tickets
    Ticket {
        #[command(subcommand)]
        ticket_cmd: TicketCommands,
    },
    /// Manage sessions
    Session {
        #[command(subcommand)]
        session_cmd: SessionCommands,
    },
    /// Inspect a ticket in a session (context, build, git checks)
    Inspect {
        #[command(flatten)]
        target: TicketTarget,
        /// Print the record as JSON instead of the readable report
        #[arg(long)]
        json: bool,
    },
    /// Edit project settings
    Edit {
        #[command(subcommand)]
        edit_cmd: EditCommands,
    },
    /// Update lore to the latest version
    Update,
    /// Print the working directory of a session (used by the shell function to cd there)
    Takeme {
        /// Session UUID prefix, shorthand, or project name (omit to list all)
        session: Option<String>,
    },
    /// Move a legacy lore (CONTEXT.md, architecture/{models,apis}.md) to a profile layout
    Migrate {
        /// backend or frontend (default: the profile in config.yml)
        #[arg(long)]
        profile: Option<String>,
        /// Show what would happen, write nothing
        #[arg(long = "dry-run")]
        dry_run: bool,
        /// Remove CONTEXT.md and migrated originals once their copies match
        #[arg(long)]
        finish: bool,
        /// The project name, confirming --finish
        #[arg(long)]
        confirm: Option<String>,
    },
    /// Print Tier 1 (INDEX, GUARDRAILS, STATE, latest log, local/) for the project you're in — for session-start hooks
    Context {
        /// How many of the latest log entries
        #[arg(long, default_value = "5")]
        entries: usize,
        /// Also print the code-linked lore files whose `paths` cover this file
        #[arg(long = "for")]
        for_path: Option<String>,
        /// Trim to this many characters (older log entries go first); the session-start hook uses 9500
        #[arg(long)]
        budget: Option<usize>,
    },
    /// Find lore that lies: stale doc references, quiet or finished-but-open tickets, stale STATE.md
    Doctor {
        /// Only these areas: docs, tickets, state, linked (default: all)
        areas: Vec<String>,
        /// Days without activity before an open ticket counts as stale
        #[arg(long = "stale-days", default_value = "3")]
        stale_days: i64,
        /// Exit 1 when anything is found (for CI / hooks)
        #[arg(long)]
        strict: bool,
        /// Findings as JSON
        #[arg(long)]
        json: bool,
        /// Also check ideas/, decisions/, bullpen/ and skills/
        #[arg(long)]
        all: bool,
    },
    /// Print a work packet for a builder agent: rules, path manifest, protected files, named tests, evidence
    Packet {
        #[command(flatten)]
        target: TicketTarget,
        /// Extra globs the builder may change (comma-separated; contracts' `paths` are included)
        #[arg(long)]
        allow: Option<String>,
        /// Extra files to open first (comma-separated)
        #[arg(long)]
        read: Option<String>,
        /// Let the builder run shell commands
        #[arg(long)]
        shell: bool,
        /// Write it to this file instead of stdout
        #[arg(long)]
        out: Option<String>,
    },
    /// Feature contracts: doc → flows → tests → tickets → status (from feature front matter)
    Contracts {
        #[arg(long)]
        json: bool,
    },
    /// Run the build loop: worktree → builder → inspect → independent reviewer → gate
    Conductor {
        #[command(subcommand)]
        conductor_cmd: ConductorCommands,
    },
    /// The session log (lore/log/)
    Log {
        #[command(subcommand)]
        log_cmd: LogCommands,
    },
    /// Show the event log (every state change lore made)
    Events {
        /// Only this project (session uuid or prefix)
        #[arg(long)]
        session: Option<String>,
        /// Only this ticket
        #[arg(long)]
        ticket: Option<String>,
        /// How many of the most recent events
        #[arg(long, default_value = "50")]
        limit: usize,
        /// One JSON object per line
        #[arg(long)]
        json: bool,
    },
    /// Print who is acting: the git username, or `<git username> <Agent> (<Model>)` for an agent
    Actor {
        /// Compose an agent's actor: the agent's name (e.g. Claude)
        #[arg(long)]
        agent: Option<String>,
        /// The model, as an id or a name (claude-fable-5-2 → Fable)
        #[arg(long)]
        model: Option<String>,
        /// Print `export LORE_ACTOR='…'` for a shell or a hook to eval
        #[arg(long = "set-env")]
        set_env: bool,
    },
    /// This project's lore status, in the shape Keel and FML share (exit 1 when not ok)
    Status {
        #[arg(long)]
        json: bool,
    },
    /// What someone on another machine needs to continue the last session
    Takeover {
        #[arg(long)]
        json: bool,
        /// A session id or prefix (default: the most recent session)
        #[arg(long)]
        session: Option<String>,
        /// How many of the last user prompts to show
        #[arg(long, default_value = "3")]
        prompts: usize,
    },
    /// Commit what changed under lore/ (only that), and with --push push the branch: lore that left this machine
    Sync {
        /// Also push the current branch to its upstream (never forced)
        #[arg(long)]
        push: bool,
        /// Commit message (default: "lore: session log and state (<actor>) [skip ci]")
        #[arg(long)]
        message: Option<String>,
        /// Print nothing
        #[arg(long)]
        quiet: bool,
    },
    /// Claude Code hook entry point: reads the hook's JSON on stdin and writes the session log
    Hook {
        /// session-start, user-prompt, post-tool, post-tool-failure, stop, session-end
        event: String,
        /// The agent's name in the actor string
        #[arg(long)]
        agent: Option<String>,
        /// session-start: don't print `lore context` (log only)
        #[arg(long = "no-context", conflicts_with = "print_context")]
        no_context: bool,
        /// session-start: print `lore context` (the default)
        #[arg(long = "print-context")]
        print_context: bool,
    },
    /// Show a dashboard in the browser
    Dashboard {
        /// Port to serve on (default: 8080)
        #[arg(long, default_value = "8080")]
        port: u16,
        /// Don't open a browser
        #[arg(long = "no-open")]
        no_open: bool,
    },
}

/// Gate fields on `ticket add` / `ticket edit` (LOR-3).
#[derive(clap::Args, Default)]
struct GateArgs {
    /// Verify step, "name: command" (repeatable); `lore inspect` runs it
    #[arg(long)]
    verify: Vec<String>,
    /// Verify step that must be seen failing before it passes (tests written first)
    #[arg(long = "verify-red")]
    verify_red: Vec<String>,
    /// Directory (relative to the project) the added verify steps run in
    #[arg(long = "verify-cwd")]
    verify_cwd: Option<String>,
    /// Timeout in seconds for the added verify steps (default 600)
    #[arg(long = "verify-timeout")]
    verify_timeout: Option<u64>,
    /// Comma-separated globs the builder may not change (replaces; re-baselines)
    #[arg(long)]
    protect: Option<String>,
    /// A criterion only a person can confirm (repeatable)
    #[arg(long)]
    manual: Vec<String>,
    /// Attempts before the ticket is blocked for a human (default 2)
    #[arg(long = "max-attempts")]
    max_attempts: Option<u32>,
    /// Remove all verify steps first
    #[arg(long = "clear-verify")]
    clear_verify: bool,
    /// Remove all manual items first
    #[arg(long = "clear-manual")]
    clear_manual: bool,
}

impl GateArgs {
    fn edit(&self) -> ticket_gate::GateEdit {
        ticket_gate::GateEdit {
            verify: self.verify.clone(),
            verify_red: self.verify_red.clone(),
            verify_cwd: self.verify_cwd.clone(),
            verify_timeout: self.verify_timeout,
            protect: self.protect.clone(),
            manual: self.manual.clone(),
            max_attempts: self.max_attempts,
            clear_verify: self.clear_verify,
            clear_manual: self.clear_manual,
        }
    }
}

/// `[SESSION] TICKET`: the session is optional inside a project (LOR-13), so
/// `lore ticket done FML-3` works and `lore ticket done 594f FML-3` still does.
#[derive(clap::Args)]
struct TicketTarget {
    /// [SESSION] TICKET_ID
    #[arg(num_args = 1..=2, required = true, value_names = ["SESSION", "TICKET_ID"])]
    args: Vec<String>,
    /// Session UUID or prefix (instead of the positional one)
    #[arg(long = "session")]
    session: Option<String>,
}

impl TicketTarget {
    fn split(&self) -> (Option<&str>, &str) {
        match self.args.as_slice() {
            [session, id] => (Some(session.as_str()), id.as_str()),
            [id] => (self.session.as_deref(), id.as_str()),
            _ => unreachable!("clap enforces 1..=2"),
        }
    }
}

#[derive(Subcommand)]
enum ConductorCommands {
    /// Show the ticket `run` would take next
    Next,
    /// Work todo tickets until none are left, the call cap is hit, or STOP is set
    Run {
        /// Only this ticket
        #[arg(long)]
        ticket: Option<String>,
        /// Stop after one ticket
        #[arg(long)]
        once: bool,
        /// Worker calls allowed in this run (default: conductor.max_calls, 20)
        #[arg(long = "max-calls")]
        max_calls: Option<u32>,
    },
    /// Continue runs a crash, STOP or the call cap interrupted
    Resume,
    /// Runs, their state and attempts
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Halt runs before their next step (this project, or --all)
    Stop {
        /// Lift the STOP instead
        #[arg(long)]
        clear: bool,
        /// Every project (~/.lore/STOP)
        #[arg(long)]
        all: bool,
    },
    /// Approve a parked ticket's manual items and finish it through the gate
    Approve {
        ticket: String,
        /// Who is approving
        #[arg(long)]
        by: String,
    },
}

#[derive(Subcommand)]
enum LogCommands {
    /// Append one entry to the session log (secrets are scrubbed first)
    Add {
        /// Who did it (default: LORE_ACTOR, else the git username, else $USER)
        #[arg(long)]
        actor: Option<String>,
        /// user, agent, tool, decision or note
        #[arg(long, default_value = "note")]
        kind: String,
        /// The agent session it belongs to (default: $LORE_SESSION; without one, a per-actor day file)
        #[arg(long)]
        session: Option<String>,
        /// The text, or `-` to read it from stdin
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// Read the session log back
    Show {
        /// 30m, 2h, 3d, 1w, 2026-12-17 or an RFC 3339 time
        #[arg(long)]
        since: Option<String>,
        /// Only actors containing this (case-insensitive)
        #[arg(long)]
        actor: Option<String>,
        /// Only this kind
        #[arg(long)]
        kind: Option<String>,
        /// Only this agent session (id or prefix)
        #[arg(long)]
        session: Option<String>,
        /// Only the last N entries
        #[arg(long)]
        last: Option<usize>,
        /// Also read log/archive/sessions/
        #[arg(long)]
        archived: bool,
        /// A JSON array of entries
        #[arg(long)]
        json: bool,
    },
    /// Move log months older than the latest --keep into lore/log/archive/
    Archive {
        #[arg(long, default_value = "3")]
        keep: usize,
    },
}

/// The CLI definition, for code that needs to know the commands (doctor).
pub fn cli_command() -> clap::Command {
    <Cli as clap::CommandFactory>::command()
}

#[derive(Subcommand)]
enum CreateCommands {
    /// Create a new project
    Project {
        /// Path to zip file to unzip into lore/workspace/
        #[arg(long)]
        unzip: Option<String>,
        /// Project name
        #[arg(long)]
        name: String,
        /// Project description
        #[arg(long)]
        description: String,
        /// Working directory
        #[arg(long = "wrk-dir")]
        wrk_dir: String,
        /// Shorthand code (e.g., DRS)
        #[arg(long)]
        shorthand: String,
        /// backend or frontend: scaffolds the shared core's Tier-1 files for it
        #[arg(long)]
        profile: Option<String>,
    },
}

#[derive(Subcommand)]
enum ListCommands {
    /// List all projects
    Projects,
}

#[derive(Subcommand)]
enum DeleteCommands {
    /// Unregister a project from this machine (its lore/ files are kept)
    Project {
        /// UUID or prefix
        input: String,
        /// Also move the project's lore/ folder to ~/.lore/trash/
        #[arg(long)]
        purge: bool,
        /// The project name, confirming --purge without a prompt
        #[arg(long)]
        confirm: Option<String>,
    },
}

#[derive(Subcommand)]
enum TicketCommands {
    /// Add a new ticket
    Add {
        /// Session UUID or prefix
        #[arg(long)]
        session: Option<String>,
        /// Ticket name
        #[arg(long)]
        name: String,
        /// Ticket description
        #[arg(long)]
        desc: Option<String>,
        /// Ticket status (backlog or todo)
        #[arg(long)]
        status: Option<String>,
        /// Ticket source
        #[arg(long)]
        source: Option<String>,
        /// Ticket priority (P0, P1, P2, P3)
        #[arg(long)]
        priority: Option<String>,
        /// Comma-separated tags
        #[arg(long)]
        tags: Option<String>,
        /// Comma-separated context file paths (relative to lore_dir)
        #[arg(long)]
        context: Option<String>,
        #[command(flatten)]
        gate: GateArgs,
    },
    /// List tickets
    List {
        /// Session UUID or prefix
        #[arg(long)]
        session: Option<String>,
        /// Filter by status
        #[arg(long)]
        status: Option<String>,
        /// Filter by priority
        #[arg(long)]
        priority: Option<String>,
    },
    /// Show ticket details
    Show {
        #[command(flatten)]
        target: TicketTarget,
    },
    /// Schedule a ticket (set status to todo)
    Schedule {
        #[command(flatten)]
        target: TicketTarget,
    },
    /// Start working on a ticket
    Start {
        #[command(flatten)]
        target: TicketTarget,
        /// Agent name
        #[arg(long)]
        agent: String,
    },
    /// Mark a ticket done — runs the gate (inspect, review, manual, protect)
    Done {
        #[command(flatten)]
        target: TicketTarget,
        /// Skip the gate. Logged loudly as `forced`; needs --reason
        #[arg(long)]
        force: bool,
        /// Why the gate is being skipped (with --force)
        #[arg(long)]
        reason: Option<String>,
    },
    /// Record an independent review (reviewer must not be the assignee)
    Review {
        #[command(flatten)]
        target: TicketTarget,
        /// Who reviewed
        #[arg(long)]
        reviewer: String,
        /// Approve: the ticket moves to review, ready for the done gate
        #[arg(long, conflicts_with = "changes", required_unless_present = "changes")]
        approve: bool,
        /// Ask for changes: back to inprogress, one attempt used (blocked at the limit)
        #[arg(long)]
        changes: bool,
        /// What the reviewer found
        #[arg(long)]
        notes: Option<String>,
    },
    /// Approve a ticket's manual items (all open ones, or --item N)
    Approve {
        #[command(flatten)]
        target: TicketTarget,
        /// Item number (1-based), repeatable
        #[arg(long = "item")]
        items: Vec<usize>,
        /// Who is approving
        #[arg(long)]
        by: String,
    },
    /// Edit a ticket
    Edit {
        #[command(flatten)]
        target: TicketTarget,
        /// New name
        #[arg(long)]
        name: Option<String>,
        /// New description
        #[arg(long)]
        desc: Option<String>,
        /// New priority
        #[arg(long)]
        priority: Option<String>,
        /// New comma-separated tags
        #[arg(long)]
        tags: Option<String>,
        /// New status
        #[arg(long)]
        status: Option<String>,
        /// Comma-separated context file paths (relative to lore_dir)
        #[arg(long)]
        context: Option<String>,
        #[command(flatten)]
        gate: GateArgs,
    },
}

#[derive(Subcommand)]
enum SessionCommands {
    /// Close a session (delete session file)
    Close {
        /// UUID or prefix (default: the project you're in)
        input: Option<String>,
    },
    /// Show session status with ticket counts
    Status {
        /// UUID or prefix (default: the project you're in)
        input: Option<String>,
    },
    /// Attach to an existing project by creating a session
    Attach {
        /// Working directory containing lore/config.yml
        #[arg(long = "wrk-dir")]
        wrk_dir: String,
    },
    /// Log a message to the active ticket in a session
    Log {
        /// [SESSION] MESSAGE — the session is optional inside a project
        #[arg(num_args = 1..=2, required = true, value_names = ["SESSION", "MESSAGE"])]
        args: Vec<String>,
        /// The ticket to log to (required when several are in progress)
        #[arg(long)]
        ticket: Option<String>,
    },
}

#[derive(Subcommand)]
enum EditCommands {
    /// Edit project settings
    Project {
        /// Session UUID or prefix (default: the project you're in)
        input: Option<String>,
        /// New project name
        #[arg(long)]
        name: Option<String>,
        /// New project description
        #[arg(long)]
        description: Option<String>,
        /// New shorthand code
        #[arg(long)]
        shorthand: Option<String>,
        /// New working directory
        #[arg(long = "wrk-dir")]
        wrk_dir: Option<String>,
    },
}

/// The event-log action for a command that changes state; None for the
/// read-only ones, which log nothing.
fn action_of(cmd: &Commands) -> Option<&'static str> {
    Some(match cmd {
        Commands::Create { .. } => "project.create",
        Commands::Delete { .. } => "project.delete",
        Commands::Edit { .. } => "project.edit",
        Commands::Ticket { ticket_cmd } => match ticket_cmd {
            TicketCommands::Add { .. } => "ticket.add",
            TicketCommands::Schedule { .. } => "ticket.schedule",
            TicketCommands::Start { .. } => "ticket.start",
            TicketCommands::Done { .. } => "ticket.done",
            TicketCommands::Review { .. } => "ticket.review",
            TicketCommands::Approve { .. } => "ticket.approve",
            TicketCommands::Edit { .. } => "ticket.edit",
            TicketCommands::List { .. } | TicketCommands::Show { .. } => return None,
        },
        Commands::Session { session_cmd } => match session_cmd {
            SessionCommands::Close { .. } => "session.close",
            SessionCommands::Attach { .. } => "session.attach",
            SessionCommands::Log { .. } => "session.log",
            SessionCommands::Status { .. } => return None,
        },
        Commands::Inspect { .. } => "ticket.inspect",
        Commands::Sync { .. } => "lore.sync",
        Commands::Migrate { dry_run: false, .. } => "project.migrate",
        Commands::Log {
            log_cmd: LogCommands::Archive { .. },
        } => "log.archive",
        Commands::Conductor { conductor_cmd } => match conductor_cmd {
            ConductorCommands::Stop { .. } => "conductor.stop",
            ConductorCommands::Approve { .. } => "conductor.approve",
            // run/resume record one event per step themselves
            _ => return None,
        },
        _ => return None,
    })
}

fn main() {
    // Exit quietly when the reader goes away (`lore context | head`) instead
    // of panicking on a broken pipe — Rust ignores SIGPIPE by default.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let cli = Cli::parse();
    let action = action_of(&cli.command);

    let result = match &cli.command {
        Commands::Version => commands::cmd_version(),
        Commands::Create { create_cmd } => match create_cmd {
            CreateCommands::Project {
                unzip,
                name,
                description,
                wrk_dir,
                shorthand,
                profile,
            } => commands::cmd_create_project(unzip.clone(), name, description, wrk_dir, shorthand, profile.as_deref()),
        },
        Commands::Recall { input, json } => commands::cmd_recall(input.as_deref(), *json),
        Commands::List { list_cmd } => match list_cmd {
            ListCommands::Projects => commands::cmd_list_projects(),
        },
        Commands::Delete { delete_cmd } => match delete_cmd {
            DeleteCommands::Project { input, purge, confirm } => {
                commands::cmd_delete_project(input, *purge, confirm.as_deref())
            }
        },
        Commands::Ticket { ticket_cmd } => match ticket_cmd {
            TicketCommands::Add {
                session,
                name,
                desc,
                status,
                source,
                priority,
                tags,
                context,
                gate,
            } => commands::cmd_ticket_add(
                session.as_deref(),
                name,
                desc.as_deref(),
                status.as_deref(),
                source.as_deref(),
                priority.as_deref(),
                tags.as_deref(),
                context.as_deref(),
                &gate.edit(),
            ),
            TicketCommands::List {
                session,
                status,
                priority,
            } => commands::cmd_ticket_list(session.as_deref(), status.as_deref(), priority.as_deref()),
            TicketCommands::Show { target } => {
                let (session, id) = target.split();
                commands::cmd_ticket_show(session, id)
            }
            TicketCommands::Schedule { target } => {
                let (session, id) = target.split();
                commands::cmd_ticket_schedule(session, id)
            }
            TicketCommands::Start { target, agent } => {
                let (session, id) = target.split();
                commands::cmd_ticket_start(session, id, agent)
            }
            TicketCommands::Done { target, force, reason } => {
                let (session, id) = target.split();
                ticket_gate::cmd_ticket_done(session, id, *force, reason.as_deref())
            }
            TicketCommands::Review {
                target,
                reviewer,
                approve,
                changes: _,
                notes,
            } => {
                let (session, id) = target.split();
                ticket_gate::cmd_ticket_review(session, id, reviewer, *approve, notes.as_deref())
            }
            TicketCommands::Approve { target, items, by } => {
                let (session, id) = target.split();
                ticket_gate::cmd_ticket_approve(session, id, items, by)
            }
            TicketCommands::Edit {
                target,
                name,
                desc,
                priority,
                tags,
                status,
                context,
                gate,
            } => commands::cmd_ticket_edit(
                target.split().0,
                target.split().1,
                name.as_deref(),
                desc.as_deref(),
                priority.as_deref(),
                tags.as_deref(),
                status.as_deref(),
                context.as_deref(),
                &gate.edit(),
            ),
        },
        Commands::Session { session_cmd } => match session_cmd {
            SessionCommands::Close { input } => commands::cmd_session_close(input.as_deref()),
            SessionCommands::Status { input } => commands::cmd_session_status(input.as_deref()),
            SessionCommands::Attach { wrk_dir } => commands::cmd_session_attach(wrk_dir),
            SessionCommands::Log { args, ticket } => match args.as_slice() {
                [session, message] => commands::cmd_session_log(Some(session), message, ticket.as_deref()),
                [message] => commands::cmd_session_log(None, message, ticket.as_deref()),
                _ => unreachable!("clap enforces 1..=2"),
            },
        },
        Commands::Inspect { target, json } => {
            let (session, id) = target.split();
            inspect::cmd_inspect(session, id, *json)
        }
        Commands::Edit { edit_cmd } => match edit_cmd {
            EditCommands::Project {
                input,
                name,
                description,
                shorthand,
                wrk_dir,
            } => commands::cmd_edit_project(
                input.as_deref(),
                name.as_deref(),
                description.as_deref(),
                shorthand.as_deref(),
                wrk_dir.as_deref(),
            ),
        },
        Commands::Update => commands::cmd_update(),
        Commands::Takeme { session } => commands::cmd_takeme(session.as_deref()),
        Commands::Migrate {
            profile,
            dry_run,
            finish,
            confirm,
        } => profile::cmd_migrate(profile.as_deref(), *finish, confirm.as_deref(), *dry_run),
        Commands::Doctor {
            areas,
            stale_days,
            strict,
            json,
            all,
        } => doctor::cmd_doctor(areas, *stale_days, *strict, *json, *all),
        Commands::Contracts { json } => contracts::cmd_contracts(*json),
        Commands::Packet {
            target,
            allow,
            read,
            shell,
            out,
        } => {
            let (session, id) = target.split();
            let csv = |s: &Option<String>| -> Vec<String> {
                s.as_deref()
                    .map(|v| {
                        v.split(',')
                            .map(|x| x.trim().to_string())
                            .filter(|x| !x.is_empty())
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let opts = packet::PacketOptions {
                allow: csv(allow),
                read: csv(read),
                shell: *shell,
                extra_rules: Vec::new(),
            };
            packet::cmd_packet(session, id, &opts, out.as_deref())
        }
        Commands::Conductor { conductor_cmd } => match conductor_cmd {
            ConductorCommands::Next => conductor::cmd_next(),
            ConductorCommands::Run {
                ticket,
                once,
                max_calls,
            } => conductor::cmd_run(ticket.as_deref(), *once, *max_calls, false),
            ConductorCommands::Resume => conductor::cmd_resume(false),
            ConductorCommands::Status { json } => conductor::cmd_status(*json),
            ConductorCommands::Stop { clear, all } => conductor::cmd_stop(*clear, *all),
            ConductorCommands::Approve { ticket, by } => conductor::cmd_approve(ticket, by),
        },
        Commands::Log { log_cmd } => match log_cmd {
            LogCommands::Archive { keep } => doctor::cmd_log_archive(*keep),
            LogCommands::Add {
                actor,
                kind,
                session,
                text,
            } => sessionlog::cmd_add(actor.as_deref(), kind, session.as_deref(), text),
            LogCommands::Show {
                since,
                actor,
                kind,
                session,
                last,
                archived,
                json,
            } => sessionlog::cmd_show(
                &sessionlog::ShowFilter {
                    since: since.as_deref(),
                    actor: actor.as_deref(),
                    kind: kind.as_deref(),
                    session: session.as_deref(),
                    last: *last,
                    archived: *archived,
                },
                *json,
            ),
        },
        Commands::Actor { agent, model, set_env } => actor::cmd_actor(agent.as_deref(), model.as_deref(), *set_env),
        Commands::Status { json } => tools::cmd_status(*json),
        Commands::Sync { push, message, quiet } => sync::cmd_sync(*push, message.as_deref(), *quiet),
        Commands::Takeover { json, session, prompts } => takeover::cmd_takeover(*json, session.as_deref(), *prompts),
        Commands::Hook {
            event,
            agent,
            no_context,
            print_context: _,
        } => hook::cmd_hook(event, agent.as_deref(), !*no_context),
        Commands::Context {
            entries,
            for_path,
            budget,
        } => profile::cmd_context(*entries, for_path.as_deref(), *budget),
        Commands::Events {
            session,
            ticket,
            limit,
            json,
        } => events::cmd_events(session.as_deref(), ticket.as_deref(), *limit, *json),
        Commands::Dashboard { port, no_open } => dashboard::cmd_dashboard(*port, !*no_open),
    };

    if let Some(action) = action {
        if let Err(e) = events::finish(action, &result) {
            eprintln!("Warning: could not append to the event log: {}", e);
        }
    }

    if let Err(e) = result {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}
