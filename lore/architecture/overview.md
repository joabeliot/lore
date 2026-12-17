# Architecture Overview — lore

Single Rust binary (`lore`, v0.2.0, edition 2021), installed to `~/.local/bin/lore`.
Source: `src/main.rs` (clap wiring), `src/commands.rs` (all command logic),
`src/models.rs` (structs + session/ticket file helpers), `src/store.rs` (atomic
writes, locked ticket updates), `src/proc.rs` (child processes with drained pipes and
process-group timeouts), `src/dashboard.rs` +
`src/dashboard.html` (embedded `tiny_http` server). Deps: clap, serde (+json/yaml),
uuid, chrono, regex, anyhow, ureq, tiny_http.

0.2.0 modules: `src/actor.rs` (who is acting), `src/scrub.rs` (secret scrubbing),
`src/sessionlog.rs` (the per-session log files), `src/hook.rs` (Claude Code hook entry points),
`src/takeover.rs`, `src/tools.rs` (`lore status`, Keel/FML probe), `src/sync.rs`.

## Storage (all plain files, no database)
- Per project: `<project>/lore/log/sessions/<day>/<file>.md`, the detailed session log, one
  file per agent session (see `features/session-log.md`).
- Global: `~/.lore/hook-sessions/<session id>.json`, what a session's later hooks need
  (actor, log file); a cache, pruned after 30 days.
- Global: `~/.lore/sessions/<uuid>.yml`, one per registered project.
- Global: `~/.lore/events.jsonl`, append-only, one JSON line per mutating command
  (`src/events.rs`; `lore events` reads it). `~/.lore/archive/sessions/` (closed
  sessions), `~/.lore/trash/` (purged lore dirs), `~/.lore/locks/` (ticket locks).
- Per project: `<project>/lore/config.yml` (session uuid, paths) and
  `<project>/lore/workspace/ticket.json` (tickets + auto-increment counter).
- Skills in `skills/` are installed into agent skill dirs by `install.sh`.

## Data flow
`Project::resolve` (`src/project.rs`: explicit uuid/prefix, else walk up from cwd to
`lore/config.yml`; a session registered here is used if one points at that lore dir, but
isn't required) → paths derived from the config file's real location → `store::update_tickets` (exclusive lock on
a file in `~/.lore/locks/` keyed by the ticket file's path; read, mutate, temp file + rename). F4 is fixed.

## Dashboard
`lore dashboard --port N` starts an HTTP server serving `dashboard.html` and JSON
endpoints that read the same session/ticket files on each request.

## Planned (ADR 0001, `decisions/conductor-and-gates.md`)
Event log, gated `done`, `verify` steps run by `inspect`, resumable runs,
`lore conductor`, richer dashboard.
