---
paths:
  - src/actor.rs
  - src/scrub.rs
  - src/sessionlog.rs
  - src/hook.rs
  - src/takeover.rs
  - src/sync.rs
  - src/tools.rs
tests:
  - tests/sessionlog.rs
  - tests/hooks.rs
  - tests/sync.rs
  - tests/hub.rs
verified_at: 2cfdd23
---
# Feature: session log, hooks, takeover (0.2.0)

**Status:** Built 2026-12-17 (LOR-24..27). Tested against simulated hook payloads; not yet run under a live Claude Code session (LOR-28).

## Why
A machine running an agent session went down and JB could not continue from his laptop. Lore has to
hold a detailed account (who said what, what the agent did, which agent) that is pushed with the repo.

## What It Does
- **Actor** (`src/actor.rs`, link contract §1): `LORE_ACTOR`, else the git username (`LORE_USER`, else `git config lore.user`, else the active `gh` login, else `git config user.name`), else `$USER`. A display name like `Joab Eliot` is not a username, so the GitHub handle wins when `gh` is signed in.
  An agent is `<git user> <Agent> (<Model>)`; the model is its family name (`claude-fable-5-2` → `Fable`).
- **Log files** (`src/sessionlog.rs`): `lore/log/sessions/<UTC day>/<HHMM>-<user>-<session8>.md` per agent
  session, `<actor>-<machine>.md` per actor, machine and day outside one. Front matter, then entries
  `### <UTC ms> <local offset> · <kind> · <actor>`. Body lines that look like a header are escaped
  with a backslash and restored on read. Appends are one `write` with O_APPEND.
- **Scrubbing** (`src/scrub.rs`): every text passes `scrub` inside `sessionlog::append`; there is no
  other write path. Rules and their limits are listed at the top of the file.
- **Hooks** (`src/hook.rs`): `lore hook session-start|user-prompt|post-tool|post-tool-failure|stop|session-end`.
  Payload fields relied on are listed at the top of the file. State per session in
  `~/.lore/hook-sessions/`. Any error or panic: stderr and exit 0.
- **Takeover** (`src/takeover.rs`): reads the pushed files only; checks in the local clone whether the
  recorded HEAD exists and is on a remote.
- **Sync** (`src/sync.rs`): `lore sync [--push]` commits `lore/` only. `LORE_AUTOSYNC=commit|push`
  makes the stop and session-end hooks start it detached. Off by default.
- **Hub** (`src/tools.rs`, link contract §2, §3): `lore status`, the Tools section of `lore context`,
  the `tools` area of `lore doctor`.

## Decisions
- One file per session, not per day or month: shared files conflict when several people and agents
  append on different branches.
- The `git:` line a turn summary records does not count `lore/log/` as uncommitted: the log is always
  dirty while its session runs. `lore status` reports lore that is not committed or pushed.
- The stop hook also logs the agent's last message (`said:`), cut at 4000 characters. The brief asked
  for a summary built from tool entries; Claude Code hands the message to the hook, and it is what a
  person taking over reads first. JB to confirm.
- Autosync is opt-in. A hook that commits and pushes on someone's branch after every turn can trigger
  CI and deploys.
- Hook events are also appended to `~/.lore/events.jsonl` (`log.add`), so the dashboard's live feed
  shows them. That file grows faster now (LOR-29).

## Edge Cases
- A hook that arrives without a SessionStart (hooks installed mid-session) starts the file itself and
  reads the model from the transcript's tail.
- A session resumed on another machine finds its file by the session id in the name and front matter.
- No `lore/` at or above the cwd: every command here does nothing and exits 0.
- A folder merely named `lore` (this repo's checkout) is not a lore dir: one of `config.yml`,
  `INDEX.md`, `GUARDRAILS.md`, `STATE.md`, `CONTEXT.md` must be in it.
