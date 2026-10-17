# Test Registry — lore

## Covered
| Area | Test file | Type | Notes |
|---|---|---|---|
| Atomic + locked writes (F4) | `src/store.rs` | unit | temp-file + rename leaves no temp files; failed update writes nothing; 16 threads lose no increments |
| Parallel CLI writes (F4) | `tests/concurrency.rs` | integration | 20 parallel `ticket add` processes → 20 tickets, unique ids, counter 21 (old binary: 17/20); a reader never sees a torn file |
| Process runner (F8) | `src/proc.rs` | unit | 5 MB of output completes; timeout kills grandchildren; a background straggler doesn't hang a finished command; exit codes; missing program |
| Destructive commands (LOR-18) | `tests/destructive.rs` | integration | delete keeps lore/; purge refuses without the exact project name (non-TTY needs `--confirm`), then moves lore/ to `~/.lore/trash/`; create refuses an existing project (nothing written, no 2nd session); keeps a config-less ticket file; refuses a contradicting shorthand |
| Project from cwd (LOR-13) | `tests/cwd.rs` | integration | every ticket/session command from a subfolder with just the id; old session-first form; explicit session beats cwd; an unattached clone (other machine's config) works and config.yml is untouched; clear error outside a project |
| Event log + archive (LOR-2) | `tests/events.rs`, `src/events.rs` | integration + unit | each mutating command appends exactly one event, read-only none; failures recorded as `error`; actor from `--agent`/`LORE_ACTOR`; 12 parallel writers → whole lines; `session close` archives; `session log` refuses to guess between parallel tickets, `--ticket` targets; `lore events` filters and logs nothing |
| Gates (LOR-3) | `src/gate.rs` (unit), `tests/gate.rs` | unit + integration | transition table (legal/illegal), status round-trip, globs, old ticket.json loads and re-saves without gate fields, reviewer ≠ author; done unreachable by edit/add, even with --force from backlog; blockers listed and nothing changed; green record at HEAD + review closes; red record / moved HEAD / stale review block; self-review refused; changes → attempts → blocked; manual items; changed protected file; red_then_green; --force needs --reason and is logged as `forced` |
| Inspect (LOR-4) | `tests/inspect.rs` | integration (fake toolchains on PATH) | red→fix→green→review→done with real inspects; nothing to run is red (F1); Flutter analyze+test, failing Flutter test is red; plain Dart uses dart; Wrangler dry-run + only npm scripts that exist; verify cwd + timeout (kills, `timed_out` recorded); 200k-line output trimmed to a 40-line tail; dirty tree recorded and blocks done; `--json`; inspect is an event |
| Profiles, migrate, context (LOR-9/10) | `tests/profiles.rs`, `src/profile.rs` | integration + unit | frontend/backend scaffolds Tier-1 stubs, lists (doesn't create) profile folders, records profile, gitignores `lore/local/` once, never overwrites; bad profile writes nothing; `edit project` keeps the profile; migrate splits CONTEXT (STATE + per-month log, order kept), copies backend files, idempotent, `--dry-run`; frontend leaves architecture for a person; `--finish` needs the name, keeps a copy that differs; `context` prints Tier 1 + latest N + local/, never OG/sessions; legacy header kept past 150 lines; silent outside a project; `--for` matches front-matter paths |
| Doctor, log archive, write-back (LOR-14/15/16/17) | `tests/doctor.rs`, `src/doctor.rs` | integration + unit | missing files / `lore` commands / `/api/` routes flagged with file:line; existing root-, lore- and bare-name refs, placeholders, fences and "not written yet" lines skipped; ideas/ only with --all, log/ never; --strict, --json; quiet ticket stale after N days; gate-passing open ticket flagged; STATE older than the log; legacy → migrate; archive keeps the latest N; `done` lists STATE/log/registry/context docs not written back (via `started_head`), and is quiet when they were |
| Contracts (LOR-11) | `tests/contracts.rs`, `src/contracts.rs` | integration + unit | front matter → contract; `lore contracts` lists flows (exists?), test-file count, ticket status, `--json`; inspect runs a contract's checks only for its listed tickets; a missing flow turns the inspect red |
| Conductor (LOR-5) | `tests/conductor.rs`, `src/conductor.rs` | integration with fake workers (ADR layer 3) + unit | todo → done on `lore/<id>` (main untouched, events per step); fail once then succeed (failure in the brief); fail always → blocked at max_attempts; hang → killed at timeout; weakened protected test → blocked; builder = reviewer refused; changes ×2 → blocked; no verdict ≠ approve; STOP mid-run halts before the next step, resume finishes without rebuilding; STOP before run starts nothing; manual → parked, loop moves on, `conductor approve` finishes; red_then_green needs a red baseline; next = priority then id; call cap pauses, resume finishes; missing config explained |
| Packets (LOR-12) | `tests/packet.rs` | integration | rules block (no shell by default), task, open-first + may-change manifest from the contract's `paths` (+ --read/--allow), protected files, named verify steps + contract checks + test files, contract text; --shell, --out; last review/failure as evidence. The conductor's builder brief is the packet (conductor suite still green) |
| Dashboard (LOR-6) | `tests/dashboard.rs`, `src/dashboard_api.rs` | integration (real server, `--no-open`, raw HTTP) + unit | every read endpoint returns JSON with the right data (board columns, ticket detail + records + blockers, events newest first); foreign Host → 403; POST without/with wrong token → 403, with the page's token → STOP set/cleared; approve needs `by`, then finishes the ticket and is an event; page carries the token, no external URLs. UI checked by hand in headless Chrome (no console errors) |
| Audit remainders (LOR-7) | `tests/audit.rs` | integration | `install.sh --claude` (temp HOME) writes a `lore context` hook, idempotent; upgrades the old installer hook, leaves a customised one alone with instructions; `--hooks` installs `post-commit`, a commit appends to `lore/CHANGELOG.md`; `doctor linked` flags paths changed since `verified_at`, `unverified`, and a non-commit; `context` lists nested lore projects (incl. a repo folder named `lore`); `lore update` explains source updates |
| Shorthands after attach | `tests/shorthand.rs` | integration | attach reads shorthand from ticket.json, points config at this checkout; ids minted/renamed correctly |

## Harness
`tests/common/mod.rs`: `Sandbox` = temp `HOME` + temp repo, runs the built binary
(`CARGO_BIN_EXE_lore`). Helpers: `create_project`, `lore`/`lore_fails`/`run`,
`tickets`/`ids`/`status`, `git_init`. Never touches the real `~/.lore`.
CI: `.github/workflows/ci.yml` runs fmt, clippy `-D warnings`, test on Linux + macOS
(local only until JB pushes).

## Not Covered
- Dashboard bind is a one-line function (`bind_addr`), not tested against a LAN address.
- Killing a writer mid-write (the ADR's crash test); covered indirectly by temp + rename.

## Planned
Four layers, defined in `decisions/conductor-and-gates.md` (Test plan): unit,
integration with temp `HOME`, conductor with fake workers, hand-run real-worker smoke.

## Known Gaps
- None accepted yet.
