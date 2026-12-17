# State

**Focus:** 0.2.0 is built and on `main`: actor identity, the detailed session log (one file per session), Claude Code hooks, `lore takeover`, `lore status`, the Keel/FML hub, `lore sync`, the installer's six hooks. It has not yet run under a live Claude Code session.
**Phase:** 0.2.0 (ADR 0001 work from October + the takeover work; 191 tests green, fmt + clippy clean; no GitHub release)
**Open:**
- LOR-28 (P0): run the hooks in a real session and compare payloads. Everything in `tests/hooks.rs` is simulated from the documented shapes.
- LOR-30 (P1): how the log leaves the machine by default. Today it is `lore sync --push` (by hand or by the agent), or `LORE_AUTOSYNC=push`, which is off.
- LOR-10 is still marked blocked: `./install.sh --claude` now does the hook swap (settings.json is backed up first). Close it once the installer has run on JB's machines.
- LOR-24..27 were closed with `--force` (inspect green, no independent reviewer overnight): JB to review.
- `lore migrate --finish --confirm lore` to retire CONTEXT.md.
- The stop hook logs the agent's last message (`said:`), beyond the brief: JB to confirm (see `features/session-log.md`, Decisions).
- LOR-19 (real agy/Codex smoke run), LOR-20 (releases), LOR-21..23, LOR-29, LOR-31, LOR-32.

**Next:**
- Install the 0.2.0 binary, run `./install.sh --claude`, then `./install.sh --verify`.
- LOR-28: one short real session in a repo with `lore/`, then read `lore takeover` from another clone.
- Decide LOR-30 before the SDK rolls the hooks out to the service repos.
- `./install.sh --merge-union <project>` in each project that has month log files.
