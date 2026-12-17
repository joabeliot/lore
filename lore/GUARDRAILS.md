# Guardrails — lore

lore is the gate every other project's agents run through. It gets held to a higher
standard than the projects it guards.

## Always
- Read existing code before writing anything. The whole CLI is ~2.7k lines; read the part you touch.
- Production-ready by default unless JB says MVP/POC.
- Tests first for gate logic (transition rules, inspect, done). A gate with no test is a suggestion.
- Tests are hermetic: point `HOME` at a temp dir. Never read or write the real `~/.lore`.
- Keep on-disk formats backward compatible: new `Ticket`/`Session` fields are `#[serde(default)]`; an old `ticket.json` must still load.
- All writes to `ticket.json` are atomic (temp file + rename) under a lock once D3 lands; never add a new plain `fs::write` to shared state.
- `inspect` is deterministic: exit 0 or non-zero, no model opinions inside it.
- Every mutating command appends one event to the event log once D4 lands.
- Confirm before any destructive operation (delete, archive, force, overwrite).
- Commit `lore/` alongside code changes. They move together.
- Everything written to the session log goes through `sessionlog::append`, which scrubs it. No second write path. A new secret shape gets a rule and a test in `src/scrub.rs`.
- A hook never fails a session: any error is a line on stderr and exit 0. Only `hook session-start` prints to stdout.
- Tests that touch Keel/FML use fake executables on a temp PATH (`tests/hub.rs`); the harness sets `LORE_NO_TOOLS=1` everywhere else.

## Never
- Push, merge, release or run `lore update` without JB's explicit OK.
- Touch `OG.md` or `MISSION.md` (human-only).
- Add a way to mark a ticket `done` that skips the gate (`--force` is allowed only if logged loudly).
- Bind the dashboard to anything but `127.0.0.1`.
- Let the builder edit tests listed in a ticket's `protect` globs.
- Edit `workspace/ticket.json` by hand; use the CLI.
- Invent subdirectories inside `lore/` outside the canonical structure (`log/sessions/` is canonical since 0.2.0).
- Log file contents or command output. Paths, line counts, the command, its exit status, the first line of a failure.
- Touch the sibling tools' repos (`../keel`, `../FML`) from here; the link is `../TOOL-LINK-CONTRACT.md`.

## Conventions
- Rust, edition 2021. Errors via `anyhow`. CLI via `clap` derive.
- Keep `main.rs` as argument wiring only; behavior lives in `commands.rs` / `dashboard.rs` / `models.rs` (split further as the conductor lands).
- Event/log timestamps are UTC RFC 3339. Session-log entries also carry the writer's local offset.
- The actor is one string everywhere: `src/actor.rs` (git username; agents `<git username> <Agent> (<Model>)`).
- Session identity is the UUID; prefixes are accepted wherever a session is taken.

## Data-loss hazards
Fixed in LOR-18: `delete project` keeps `lore/` (`--purge` moves it to `~/.lore/trash/`
after the project name is confirmed); `create project` refuses an existing project and
never overwrites a ticket file. Still: never run destructive commands on this repo's
own `lore/`, and commit `lore/` before experimenting.

## ADR 0001 findings F1–F9
All fixed on the slice branches (LOR-1…4); see the Progress list in
`decisions/conductor-and-gates.md`. `lore ticket done` is now gated: inspect green at
HEAD, independent review, manual items, protected files.
