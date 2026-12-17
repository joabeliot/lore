<div align="center">
  <h1>🗂️ Lore</h1>
  <p><em>Keep your AI agents in the loop — project memory for the age of AI-assisted development.</em></p>
</div>

<p align="center">
  <a href="#quick-start">Quick Start</a> •
  <a href="#claude-code-setup">Claude Code Setup</a> •
  <a href="#how-it-works">How It Works</a> •
  <a href="#cli-commands">CLI Commands</a> •
  <a href="#skills">Skills</a> •
  <a href="#installation">Installation</a>
</p>

---

**Lore** is a project memory system for AI-assisted development. It gives your AI agents (Claude, Gemini, Codex, Hermes) the context they need to work effectively on your projects — without you having to re-explain everything every session.

It's two things in one:

1. **A CLI tool** (`lore`) — manage project sessions, tickets, and context
2. **A set of AI skills** — teach your agents how to use lore effectively

---

## Quick Start

```bash
# Install the CLI + wire into Claude Code automatically
curl -fsSL https://raw.githubusercontent.com/joabeliot/lore/main/install.sh | bash

# Confirm Claude Code is wired up
./install.sh --verify

# Create a project
lore create project \
  --name "my-app" \
  --description "What my app does" \
  --wrk-dir "/path/to/project" \
  --shorthand MYA

# Add tickets
lore ticket add --name "Build auth" --priority P1 --context "features/auth.md"

# Work with agents
lore ticket start MYA-1 --agent claude
# ... agent builds the feature ...
lore inspect MYA-1   # Pre-PR gate
lore ticket done MYA-1
```

---

## Claude Code Setup

Lore is designed to work hands-free with Claude Code. The installer auto-detects Claude Code and wires everything in — no manual config.

### What the installer does

1. **Installs the `lore` CLI** binary to `~/.local/bin/lore`
2. **Wires six hooks** into `~/.claude/settings.json`, each one `lore hook <event>`:

   | Claude Code event | Hook | What it does |
   |---|---|---|
   | `SessionStart` | `lore hook session-start` | Works out who is acting (`joabeliot Claude (Fable)`), logs the session's start (model, branch, machine), prints `lore context` (Tier 1) for the model |
   | `UserPromptSubmit` | `lore hook user-prompt` | Logs your message verbatim, as you |
   | `PostToolUse`, `PostToolUseFailure` | `lore hook post-tool`, `post-tool-failure` | Logs what the agent did: edits (path + line counts), commands (exit status, first line of a failure), commits, pushes, test runs |
   | `Stop` | `lore hook stop` | Logs a turn summary: files changed, commands, commits, git state, the agent's last message |
   | `SessionEnd` | `lore hook session-end` | Logs the end and the git state left behind |

3. **Installs the lore skill** to `~/.claude/skills/lore/SKILL.md` — teaches Claude how to use the lore system

The hooks do nothing in a folder without `lore/`, never fail a session (any error is a line on stderr and exit 0), and take a few milliseconds each. Your other hooks and settings are kept, `settings.json` is backed up (`settings.json.lore-backup-<time>`) before any change, and an older lore `SessionStart` hook (the `tail -150 CONTEXT.md` one, or 0.1's `lore context`) is swapped for the new one.

### Install

```bash
curl -fsSL https://raw.githubusercontent.com/joabeliot/lore/main/install.sh | bash
```

### Verify

After installing, confirm everything is wired correctly:

```bash
./install.sh --verify
```

Expected output:
```
[lore] ✓ SessionStart        → lore hook session-start
[lore] ✓ UserPromptSubmit    → lore hook user-prompt
[lore] ✓ PostToolUse         → lore hook post-tool
[lore] ✓ PostToolUseFailure  → lore hook post-tool-failure
[lore] ✓ Stop                → lore hook stop
[lore] ✓ SessionEnd          → lore hook session-end
[lore] ✓ ~/.local/bin/lore (lore 0.2.0) has `lore hook`
[lore] ✓ Skill installed at ~/.claude/skills/lore/SKILL.md
```

If any line shows `✗`, the output tells you exactly which command to run to fix it.

### Re-install or repair

```bash
./install.sh --claude
```

This is idempotent — safe to run multiple times. It skips anything already in place and re-verifies at the end.

### How it works in practice

Once wired, Claude Code reads your project's lore at the start of every session automatically, and every session writes its own log into the project's `lore/`. You don't need to tell it to.

---

## The Session Log and Takeover

When the machine running a session goes down, someone else has to be able to continue from another one. Lore keeps a detailed account for that: who said what, what the agent did, which agent did it.

**Who** is one string everywhere (the same rule Keel and FML use):

- a person is their git username, e.g. `joabeliot` (`LORE_USER`, else `git config lore.user`, else the active `gh` login, else `git config user.name`)
- an agent is `<git username> <Agent> (<Model>)`, e.g. `joabeliot Claude (Fable)`

`lore actor` prints it: `LORE_ACTOR` if set (the session-start hook exports it), else the git username, else `$USER`.

**Where:** one file per session, so two people or agents on different branches never touch the same file and the log never merge-conflicts:

```
lore/log/sessions/2026-12-17/0304-joabeliot-00893aaf.md     ← one agent session (written by the hooks)
lore/log/sessions/2026-12-17/joabeliot-macbook.md           ← `lore log add` outside a session
lore/log/2026-12.md                                         ← the month's narrative, written by people and agents
```

**What an entry looks like** (UTC time, the writer's local offset, kind, actor):

```markdown
### 2026-12-17T03:04:05.123Z +05:30 · user · joabeliot
the prompt, verbatim

### 2026-12-17T03:04:19.870Z +05:30 · tool · joabeliot Claude (Fable)
$ cargo test
→ tests failed, exit 101: error[E0425]: cannot find value `x`
```

Every text is **scrubbed of secrets before it is written**: provider keys, tokens, passwords, `SECRET=value`, private key blocks, JWTs, credentials in URLs become `<redacted>`. File contents and command output are never logged.

```bash
lore log add "decided to keep one file per session" --kind decision
lore log show --since 2h --actor claude        # read it back (--json for a parseable array)
lore takeover                                  # where the last session left off
lore sync --push                               # commit lore/ only, and push it
```

`lore takeover` reads only files that are pushed with the repo, so it works from a fresh clone: the last session's actor, model, machine and branch, the last prompts, what the agent did since, which files changed and whether that work is committed and pushed, tickets in progress, the next step, and the git commands to get the same state.

**The log has to leave the machine to be of use.** `lore sync --push` commits what changed under `lore/` (nothing else) and pushes the branch. To have the hooks do it after every turn, set `LORE_AUTOSYNC=push` (or `commit`) in the environment Claude Code runs in. It is off by default, since it commits and pushes on your branch.

Add `merge=union` for the shared month files once per project: `./install.sh --merge-union <project>`.

### Keel and FML

Lore, [Keel](https://github.com/joabeliot/keel) (environments) and FML (flow tests) are separate tools that use each other when installed:

- `lore context` ends with a **Tools** section: one line each from `keel status --json` and `fml status --json`
- `lore doctor` includes their errors and warnings (`keel: …`, `fml: …`)
- `lore status [--json]` reports lore's own state in the same shape (tickets in progress, STATE age, doctor findings, lore that isn't pushed)
- Keel and FML write what they do into the session log with `lore log add --kind tool`

A missing tool is simply absent; a slow or broken one is a single line, never an error.

---

## How It Works

Lore stores project context in two places:

| Where | What | Purpose |
|---|---|---|
| `~/.lore/sessions/` | Global session registry (YAML) | One file per project — links the CLI to the project's lore folder |
| `lore/` in your project | Project lore folder | Markdown files: features, architecture, decisions, testing, guardrails |

The `lore` CLI bridges these two — it reads your session to know which project you're working on, then reads/writes tickets and context from the project's lore folder.

**The key insight:** Tickets reference context files in your lore folder. When you delegate to an AI agent, lore hands over the ticket + the relevant feature docs + architecture docs + decisions. The agent builds from your lore, not from guesswork.

---

## CLI Commands

```
lore create project     Create a new project session
lore recall             Print project context (human or --json)
lore list projects      List all registered sessions
lore delete project     Unregister a project here (lore/ kept; --purge trashes it)
lore ticket add         Add a ticket (auto-incrementing ID)
lore ticket list        List tickets (filter by status/priority)
lore ticket show        Show ticket details
lore ticket schedule    backlog → todo
lore ticket start       todo → inprogress (assign an agent)
lore ticket review      Independent review: --approve (→ review) or --changes
lore ticket approve     Approve a ticket's manual items
lore ticket done        → done, only if the gate passes (see the lore skill)
lore ticket edit        Edit ticket fields (context, priority, etc.)
lore session attach     Register an existing project's lore folder
lore session close      Close a session (archived to ~/.lore/archive/sessions/)
lore session status     Show ticket counts per state
lore session log        Log a message to a ticket (--ticket when several are active)
lore events             The event log: every state change, who made it, the outcome
lore dashboard          Localhost board, live feed, ticket detail, alerts, runs; STOP + approve-manual
lore conductor          Run todo tickets: worktree → builder → inspect → reviewer → gate (see lore/features/conductor.md)
lore packet             A work packet for a builder agent (rules, path manifest, protected files, named tests)
lore contracts          Feature docs as contracts: flows, tests, tickets and their status
lore doctor             Stale doc references, quiet or finished-but-open tickets, stale STATE.md
lore log archive        Move old log months and session-log days to log/archive/
lore log add            Append an entry to the session log (--kind, --actor, --session; `-` reads stdin)
lore log show           Read the session log (--since, --actor, --kind, --session, --last, --json)
lore actor              Who is acting: git username, or "<git username> <Agent> (<Model>)"
lore takeover           What another machine needs to continue the last session (--json)
lore status             Lore's status in the shape Keel and FML share (--json; exit 1 when not ok)
lore sync               Commit lore/ only; --push sends it
lore hook <event>       Claude Code hook entry point (reads the hook JSON on stdin)
lore context            Tier 1 for the project you're in, plus the Tools section
lore inspect            Run a ticket's checks + verify steps; writes a record the done gate reads
lore edit project       Edit project settings
lore update             Self-update
```

---

## Skills

Lore ships with AI agent skills that teach your tools how to use the system:

| Skill | What it teaches |
|---|---|
| **lore** | How the lore memory system works — CLI usage, ticket lifecycle, context files |
| **larn** | How to orchestrate agents — planning, delegation, build loops, inspect |
| **limn** | How to ideate and package ideas into lore-ready form |

Skills for Claude Code are installed automatically by the default installer. For other tools:

```bash
./install.sh --skill-dir ~/.hermes/skills/lore       # For Hermes
./install.sh --skill-dir ~/.claude/skills/lore        # For Claude Code (manual)
```

---

## Installation

### Via curl — recommended, does everything in one shot

```bash
curl -fsSL https://raw.githubusercontent.com/joabeliot/lore/main/install.sh | bash
```

Installs the CLI, wires the Claude Code hooks, and copies the skill. Run `./install.sh --verify` after to confirm.

### Flags

| Flag | What it does |
|---|---|
| *(none)* | Install CLI + auto-wire Claude Code if detected |
| `--claude` | (Re-)install the Claude Code hooks and skill only |
| `--verify` | Check that the Claude Code hooks are correctly installed — no writes |
| `--merge-union <path>` | Add `merge=union` for lore's log files to a project's `.gitattributes` |
| `--skill-dir <path>` | Install a skill to a custom directory |
| `--skill <name>` | Which skill to install: `lore` (default), `larn`, `limn`, `all` |
| `--hooks <path>` | Install git hooks into a project directory |

### From source

```bash
git clone https://github.com/joabeliot/lore.git
cd lore
./install.sh
```

Requires Rust if no pre-built binary is available for your platform. See [rustup.rs](https://rustup.rs).

---

## Project Structure

Every project gets a shared core. A **profile** (`backend` or `frontend`) adds the folders that kind of project needs, so small projects aren't left with empty stubs.

> **Status:** `lore create project --profile backend|frontend` scaffolds the shared core (LOR-9); `lore migrate` moves a legacy lore over; `lore context` prints Tier 1 for session-start hooks (LOR-10). Full spec in `skills/lore/SKILL.md`.

```
project/
├── lore/
│   ├── INDEX.md              ← TOC + loading guide
│   ├── GUARDRAILS.md         ← Rules true on every machine
│   ├── STATE.md              ← Current Focus / Phase / Open / Next
│   ├── log/YYYY-MM.md        ← Narrative log, one file per month
│   ├── log/sessions/<day>/   ← Detailed session log, one file per session (hook-written)
│   ├── sessions/             ← Raw auto-captured logs (never auto-loaded)
│   ├── local/                ← This machine only (gitignored)
│   ├── domain/               ← glossary.md + rules/<rule>.md
│   ├── features/<area>/      ← One file per flow (code-linked)
│   ├── decisions/NNNN-slug.md
│   ├── testing/registry.md
│   ├── references.md         ← Pointers to docs outside lore/
│   ├── workspace/ticket.json ← Tickets (managed by the CLI)
│   ├── config.yml            ← Project config (references session)
│   ├── OG.md, MISSION.md     ← Human-only
│   └── …profile folders (below)
└── CLAUDE.md or AGENTS.md    ← AI entry point
```

| Profile | Adds |
|---|---|
| **backend** | `architecture/` (overview, services, data/models, data/migrations, jobs, security), `apis/`, `contracts/consumers/` + `contracts/upstream/`, `ops/` (environments, deploy, runbooks, incidents, observability) |
| **frontend** | `architecture/` (overview, modules, navigation, state, environments), `design/` (system, copy), `contracts/<service>.md`, `platform/` (ios, android, web), `analytics.md`, `ops/` (release, runbooks) |

Files under `features/`, `architecture/modules|services/`, `apis/` and `contracts/` start with front matter (`paths`, `tests`, `verified_at`) linking them to the code they describe. That lets agents load the right file for the folder being edited and lets staleness be detected.

Existing projects on `CONTEXT.md` keep working; see *Migrating a legacy lore* in the skill.

---

## License

MIT
