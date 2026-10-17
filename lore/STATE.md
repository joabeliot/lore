# State

**Focus:** ADR 0001 is built: gates, inspect records, event log, conductor, dashboard, profiles, doctor. All on local stacked branches `lor-1-slice0` → … → `lor-7-audit`, unpushed, waiting for JB's review.
**Phase:** R&D → feature-complete for ADR 0001 (v0.1.0 code, 125 tests green, fmt + clippy clean; not released)
**Open:**
- JB to review the stack; push and merge are JB's call (GUARDRAILS).
- LOR-10 is blocked on JB: swap the SessionStart hook to `lore context` (`./install.sh --claude` upgrades the stock hook; this machine's hook is customised, so edit it by hand).
- `lore migrate --finish --confirm lore` to retire CONTEXT.md.
- The installed `~/.local/bin/lore` is still the old 0.1.0. It can't read tickets in `review`/`blocked`, so install the new build before using lore on this repo.
- LOR-19 (real agy/Codex smoke run), LOR-20 (releases), LOR-21..23.

**Next:**
- Review and merge the stack in branch order.
- Install the new binary and swap the hook.
- LOR-19 supervised conductor run.
- Give lore's own tickets a clippy verify step (`--verify "lint: cargo clippy --all-targets -- -D warnings"`): inspect runs build + test only, and a clippy error slipped past it once (fixed in 74359e0).
