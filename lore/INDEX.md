# lore Index — lore (inception)

**Profile:** backend (migrated 2026-10-17 with `lore migrate`; `CONTEXT.md` is kept until JB runs `lore migrate --finish --confirm lore`, but `STATE.md` + `log/` are the source of truth now)
**Always load:** `GUARDRAILS.md`, `STATE.md`, latest entries in `log/` — `lore context` prints them

## Tier 2 — Load When Relevant
| File / Dir | Load when |
|---|---|
| `workspace/ticket.json` | Use `lore ticket list` — never edit directly |
| `architecture/overview.md` | Making structural changes (modules, storage, dashboard) |
| `architecture/data/models.md` | Touching Session / Ticket / Config structs or on-disk formats |
| `apis/main.md` | Changing CLI surface or dashboard endpoints |
| `decisions/conductor-and-gates.md` | Conductor, gates, event log, resume, dashboard (ADR 0001, findings F1–F9, test plan) |
| `decisions/agent-orchestration-model.md` | Delegating to agy/Codex/Hermes; worker permissions; why no framework |
| `features/conductor.md` | Working on `lore conductor` |
| `features/session-log.md` | Actor, session log, hooks, takeover, sync, `lore status`, Keel/FML hub (0.2.0) |
| `features/takeme.md` | Touching `lore takeme` or the shell wrapper |
| `ideas/doorstallor-pilot-findings.md` | Starting the pilot on doorstallor; what its gate lacks |
| `ideas/overnight-runs.md` | Anything unattended (preconditions live here) |
| `decisions/project-profiles.md` | Working on profiles, STATE/log split, front matter, migration (LOR-8/9/10) |
| `testing/registry.md` | Writing or reviewing tests |
| `bullpen/` | Orchestrating — agents, priority order, invocation quirks |

## Human-Only (Never auto-load)
`OG.md` — raw dev journal
`MISSION.md` — project soul
`CHANGELOG.md` — git history (hook-generated, not installed yet)

## Proposed Additions
Agent-suggested lore expansions pending human review.
- [none yet]
