mod commands;
mod dashboard;
mod events;
mod models;
mod proc;
mod project;
mod store;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "lore", about = "Lore - Project session and ticket management", version)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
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
    /// Show a dashboard in the browser
    Dashboard {
        /// Port to serve on (default: 8080)
        #[arg(long, default_value = "8080")]
        port: u16,
    },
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
        /// Ticket status (backlog, todo, inprogress, done)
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
    /// Mark a ticket as done
    Done {
        #[command(flatten)]
        target: TicketTarget,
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
            TicketCommands::Edit { .. } => "ticket.edit",
            TicketCommands::List { .. } | TicketCommands::Show { .. } => return None,
        },
        Commands::Session { session_cmd } => match session_cmd {
            SessionCommands::Close { .. } => "session.close",
            SessionCommands::Attach { .. } => "session.attach",
            SessionCommands::Log { .. } => "session.log",
            SessionCommands::Status { .. } => return None,
        },
        _ => return None,
    })
}

fn main() {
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
            } => commands::cmd_create_project(unzip.clone(), name, description, wrk_dir, shorthand),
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
            } => commands::cmd_ticket_add(
                session.as_deref(),
                name,
                desc.as_deref(),
                status.as_deref(),
                source.as_deref(),
                priority.as_deref(),
                tags.as_deref(),
                context.as_deref(),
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
            TicketCommands::Done { target } => {
                let (session, id) = target.split();
                commands::cmd_ticket_done(session, id)
            }
            TicketCommands::Edit {
                target,
                name,
                desc,
                priority,
                tags,
                status,
                context,
            } => commands::cmd_ticket_edit(
                target.split().0,
                target.split().1,
                name.as_deref(),
                desc.as_deref(),
                priority.as_deref(),
                tags.as_deref(),
                status.as_deref(),
                context.as_deref(),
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
        Commands::Inspect { target } => {
            let (session, id) = target.split();
            commands::cmd_inspect(session, id)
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
        Commands::Events {
            session,
            ticket,
            limit,
            json,
        } => events::cmd_events(session.as_deref(), ticket.as_deref(), *limit, *json),
        Commands::Dashboard { port } => dashboard::cmd_dashboard(*port),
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
