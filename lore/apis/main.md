# Interfaces — lore

Stub. Source of truth: `src/main.rs` (CLI) and `handle_request` in `src/dashboard.rs`.

## CLI surface (v0.2.0)
version · create project · recall · list projects · delete project ·
ticket add/list/show/schedule/start/done/edit · session close/status/attach/log ·
inspect · edit project · update · takeme · dashboard · events ·
actor · log add/show/archive · hook · takeover · status · sync · context (0.2.0, see `features/session-log.md`)
Ticket commands take `[SESSION] TICKET_ID`; inside a project the session is optional (LOR-13).
Mutating commands each append one event (`main.rs::action_of` is the list).

## Dashboard (LOR-6) — `lore dashboard [--port 8080] [--no-open]`, 127.0.0.1 only
Every request needs a `localhost`/`127.0.0.1` Host header (DNS rebinding). Views: board, live feed,
ticket detail, alerts, runs, contracts, session log.
- GET `/api/v2/projects` · `/api/board?session=` · `/api/ticket?session=&id=` · `/api/events?session=&limit=` · `/api/log?session=&limit=` ·
  `/api/runs` · `/api/alerts` · `/api/contracts?session=`
- POST `/api/stop` `{session|all, clear?}` · `/api/approve` `{session, ticket, by}` — need header
  `X-Lore-Token` (a per-process token only the served page has; a custom header forces a CORS preflight
  this server never approves, so other sites can't press the buttons). Both append an event.

## Older dashboard endpoints (JSON, GET; kept for scripts)
`/api/overview` · `/api/projects` · `/api/stats` · `/api/activity` · `/api/tickets` ·
`/api/projects/<shorthand>` (+ `/tickets`, `/sessions`) · `/api/project_names`

## Gotchas
- Dashboard currently binds `0.0.0.0` (ADR F9, to be `127.0.0.1`).
- `inspect` exits the process with code 1 on failure (`std::process::exit`).
