# Feature: lore conductor

**Status:** Built (LOR-5, 2026-10-17) and tested with fake workers. Not yet run with real agy/Codex (ADR test plan layer 4: one smoke run by hand).

## What It Does
`lore conductor run` works `todo` tickets (priority, then lowest id) through:
worktree `~/.lore/worktrees/<project>/<ticket>` on branch `lore/<ticket>` → baseline inspect when a
verify step is `red_then_green` (it must be red) → builder → commit → `lore inspect` in the worktree →
reviewer (never the builder) → done gate → `done` | another attempt | `blocked` (attempts used) |
parked (open manual items). Nothing is pushed or merged: a done ticket is a branch for a person to PR.

Commands: `next`, `run [--ticket ID] [--once] [--max-calls N]`, `resume`, `status [--json]`,
`stop [--clear] [--all]`, `approve <ID> --by <name>`.

## Configuration (`lore/config.yml`)
```yaml
conductor:
  builder: agy
  reviewer: codex
  max_calls: 20          # worker calls per run, builder + reviewer
  workers:
    agy:   { cmd: "agy --print --print-timeout 1500 \"$(cat {brief})\"", timeout_secs: 1800 }
    codex: { cmd: "codex exec \"$(cat {brief})\"", timeout_secs: 900 }
```
Each `cmd` runs with `sh -c` in the worktree. Placeholders `{brief}` `{worktree}` `{ticket}` `{verdict}`
`{attempt}` `{role}`, also exported as `LORE_BRIEF`, `LORE_WORKTREE`, … The reviewer writes one line to
`{verdict}`: `approve` or `changes: <notes>`; anything else (or nothing) counts as changes.
The worker command lines above are examples: agy/Codex flags are unverified for headless use (see
`decisions/agent-orchestration-model.md`).

## Enforced in code
- Builder ≠ reviewer (config refused), and the reviewer can't be the ticket's assignee.
- Attempts: a red inspect, an empty build, a timeout or a "changes" review each use one; at
  `max_attempts` (default 2) the ticket is `blocked`.
- Worker timeouts kill the whole process group (`src/proc.rs`).
- Run-level call cap (`max_calls` / `--max-calls`): the run pauses; `resume` continues.
- STOP: `~/.lore/runs/<project>/STOP` (`conductor stop`) or `~/.lore/STOP` (`--all`), checked before every step.
- Protected files: baseline hashed at start; a builder that edits them is refused by the gate.
- Every step appends an event (`conductor.start|baseline|build|inspect|review|park|block|done|stop`).

## State
`~/.lore/runs/<project>/<ticket>.json` (state, attempt, worker, worktree, branch, base, timestamps),
plus the brief (the `lore packet` for the worktree, LOR-12), review brief, verdict and one log per worker
call alongside it. A worker with `shell: true` in its config gets a packet that allows shell commands.

## Edge Cases
- Unautomatable criteria → `manual` → parked (ticket `blocked`), loop continues; `conductor approve` finishes it.
- Worker hangs → timeout + kill → attempt used.
- Builder weakens a test → protected hash differs → blocked.
- Crash or STOP mid-run → `resume` continues from the recorded step without re-running finished steps.

## Open Questions
- Worktree cleanup after a branch is merged (`git worktree remove`): manual for now.
- First supervised run with real agy/Codex (layer 4).
