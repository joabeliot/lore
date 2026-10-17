// `lore conductor` (ADR 0001 D5, D6; LOR-5).
//
// Runs the build loop for tickets, with every rule enforced in code:
//
//   pick the next `todo` (priority, then id)
//   → worktree ~/.lore/worktrees/<project>/<ticket> on branch lore/<ticket>
//   → baseline inspect when a verify step is red_then_green (it must be red)
//   → builder (worker from config.yml), timeout kills its process group
//   → commit what it changed → inspect → reviewer (never the builder)
//   → gate → done | another attempt | blocked (attempts used) | parked (manual)
//
// Limits: the ticket's max_attempts, a run-level call cap (max_calls), and a
// STOP file (~/.lore/runs/<project>/STOP, or ~/.lore/STOP for everything)
// checked before every step. State is written to
// ~/.lore/runs/<project>/<ticket>.json after every step, so `conductor
// resume` picks up where a crash or a STOP left off. Nothing is pushed or
// merged: a done ticket is a branch for a person to open a PR from.

use crate::events::{self, Event};
use crate::gate::{self, done_blockers, is_author};
use crate::inspect;
use crate::models::*;
use crate::proc;
use crate::project::Project;
use crate::store::{atomic_write, update_tickets};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

// ─── Run state ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RunState {
    pub ticket: String,
    /// baseline | building | inspecting | reviewing | done | blocked | parked | stopped
    pub state: String,
    pub attempt: u32,
    pub worker: String,
    pub worktree: String,
    pub branch: String,
    pub base: String,
    #[serde(default)]
    pub pid: Option<u32>,
    pub started: String,
    pub updated: String,
    #[serde(default)]
    pub detail: Option<String>,
}

impl RunState {
    fn terminal(&self) -> bool {
        matches!(self.state.as_str(), "done" | "blocked" | "parked")
    }
}

pub fn runs_dir(uid: &str) -> PathBuf {
    PathBuf::from(format!(
        "{}/.lore/runs/{}",
        std::env::var("HOME").unwrap_or_default(),
        uid
    ))
}

fn run_path(uid: &str, ticket: &str) -> PathBuf {
    runs_dir(uid).join(format!("{ticket}.json"))
}

fn load_run(uid: &str, ticket: &str) -> Option<RunState> {
    serde_json::from_str(&std::fs::read_to_string(run_path(uid, ticket)).ok()?).ok()
}

pub fn load_runs(uid: &str) -> Vec<RunState> {
    let mut v: Vec<RunState> = std::fs::read_dir(runs_dir(uid))
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a: &RunState, b| a.ticket.cmp(&b.ticket));
    v
}

fn save_run(uid: &str, r: &mut RunState) -> anyhow::Result<()> {
    r.updated = chrono::Utc::now().to_rfc3339();
    atomic_write(run_path(uid, &r.ticket), serde_json::to_string_pretty(r)?.as_bytes())
}

// ─── STOP ───────────────────────────────────────────────────────────────────

fn stop_files(uid: &str) -> [PathBuf; 2] {
    [
        runs_dir(uid).join("STOP"),
        PathBuf::from(format!("{}/.lore/STOP", std::env::var("HOME").unwrap_or_default())),
    ]
}

pub fn stopped(uid: &str) -> Option<PathBuf> {
    stop_files(uid).into_iter().find(|f| f.exists())
}

// ─── The run ────────────────────────────────────────────────────────────────

struct Ctx<'a> {
    p: &'a Project,
    cfg: &'a ConductorConfig,
    calls: u32,
    max_calls: u32,
    quiet: bool,
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Done,
    Blocked(String),
    Parked(String),
    Stopped(String),
    Capped,
}

impl Ctx<'_> {
    fn say(&self, s: impl AsRef<str>) {
        if !self.quiet {
            println!("{}", s.as_ref());
        }
    }

    fn event(&self, ticket: &str, action: &str, result: &str, detail: impl Into<String>) {
        let _ = events::append(&Event {
            ts: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            session: Some(self.p.uid.clone()),
            project: Some(self.p.name.clone()),
            ticket: Some(ticket.to_string()),
            actor: "conductor".into(),
            action: format!("conductor.{action}"),
            result: result.into(),
            detail: Some(detail.into()),
        });
    }

    fn check_stop(&self, r: &mut RunState) -> anyhow::Result<Option<Outcome>> {
        if let Some(f) = stopped(&self.p.uid) {
            r.state = format!("stopped:{}", r.state);
            r.detail = Some(format!("STOP file {}", f.display()));
            save_run(&self.p.uid, r)?;
            self.event(
                &r.ticket,
                "stop",
                "stopped",
                format!("halted before the next step ({})", f.display()),
            );
            return Ok(Some(Outcome::Stopped(format!("STOP file present: {}", f.display()))));
        }
        Ok(None)
    }
}

/// Mutate one ticket under the lock.
fn with_ticket<T>(p: &Project, id: &str, f: impl FnOnce(&mut Ticket) -> anyhow::Result<T>) -> anyhow::Result<T> {
    update_tickets(&p.ticket_path, &p.shorthand, |tf| {
        let t = tf
            .tickets
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| anyhow::anyhow!("Ticket '{}' not found", id))?;
        f(t)
    })
}

fn ticket(p: &Project, id: &str) -> anyhow::Result<Ticket> {
    load_ticket_file(&p.ticket_path, &p.shorthand)?
        .tickets
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| anyhow::anyhow!("Ticket '{}' not found", id))
}

fn log(event: &str, detail: &str) -> TicketLog {
    TicketLog {
        at: chrono::Utc::now().to_rfc3339(),
        event: event.into(),
        detail: Some(detail.into()),
    }
}

fn git(dir: &str, args: &[&str]) -> anyhow::Result<String> {
    let out = std::process::Command::new("git").args(args).current_dir(dir).output()?;
    if !out.status.success() {
        anyhow::bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn priority_rank(p: &Priority) -> u8 {
    match p {
        Priority::P0 => 0,
        Priority::P1 => 1,
        Priority::P2 => 2,
        Priority::P3 => 3,
    }
}

fn id_number(id: &str) -> u64 {
    id.rsplit('-').next().and_then(|n| n.parse().ok()).unwrap_or(u64::MAX)
}

/// The next ticket the conductor would take: highest priority `todo`, lowest id.
pub fn next_ticket(p: &Project) -> anyhow::Result<Option<Ticket>> {
    let mut todo: Vec<Ticket> = load_ticket_file(&p.ticket_path, &p.shorthand)?
        .tickets
        .into_iter()
        .filter(|t| t.status == TicketStatus::Todo)
        .collect();
    todo.sort_by_key(|t| (priority_rank(&t.priority), id_number(&t.id)));
    Ok(todo.into_iter().next())
}

fn config(p: &Project) -> anyhow::Result<ConductorConfig> {
    let cfg = read_config(&p.config_file)?.conductor.ok_or_else(|| {
        anyhow::anyhow!(
            "no `conductor:` in {} — add builder, reviewer and workers (see `lore conductor --help` / the lore skill)",
            p.config_file
        )
    })?;
    for role in [&cfg.builder, &cfg.reviewer] {
        if !cfg.workers.contains_key(role) {
            anyhow::bail!("conductor worker '{}' has no entry under conductor.workers", role);
        }
    }
    if cfg.builder.eq_ignore_ascii_case(&cfg.reviewer) {
        anyhow::bail!(
            "builder and reviewer are both '{}': a worker can't review its own work",
            cfg.builder
        );
    }
    Ok(cfg)
}

pub fn cmd_run(only: Option<&str>, once: bool, max_calls: Option<u32>, quiet: bool) -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    let cfg = config(&p)?;
    let mut ctx = Ctx {
        p: &p,
        max_calls: max_calls.unwrap_or(cfg.max_calls),
        cfg: &cfg,
        calls: 0,
        quiet,
    };
    let mut summary: Vec<(String, Outcome)> = Vec::new();
    loop {
        if let Some(f) = stopped(&p.uid) {
            ctx.say(format!("⏹  STOP file present ({}); not starting anything", f.display()));
            break;
        }
        let id = match only {
            Some(id) if summary.is_empty() => id.to_string(),
            Some(_) => break,
            None => match next_ticket(&p)? {
                Some(t) => t.id,
                None => break,
            },
        };
        let outcome = process(&mut ctx, &id)?;
        let halt = matches!(outcome, Outcome::Stopped(_) | Outcome::Capped);
        summary.push((id, outcome));
        if once || halt {
            break;
        }
    }
    report(&ctx, &summary);
    Ok(())
}

pub fn cmd_resume(quiet: bool) -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    let cfg = config(&p)?;
    let mut ctx = Ctx {
        p: &p,
        max_calls: cfg.max_calls,
        cfg: &cfg,
        calls: 0,
        quiet,
    };
    let pending: Vec<RunState> = load_runs(&p.uid).into_iter().filter(|r| !r.terminal()).collect();
    if pending.is_empty() {
        ctx.say("Nothing to resume: every run is done, blocked or parked.");
        return Ok(());
    }
    let mut summary = Vec::new();
    for r in pending {
        if stopped(&p.uid).is_some() {
            break;
        }
        // A stop marks the step it halted before; carry on from that step.
        if let Some(step) = r.state.strip_prefix("stopped:") {
            let mut r2 = r.clone();
            r2.state = step.to_string();
            save_run(&p.uid, &mut r2)?;
        }
        ctx.say(format!(
            "↻ resuming {} at '{}'",
            r.ticket,
            r.state.trim_start_matches("stopped:")
        ));
        let outcome = process(&mut ctx, &r.ticket)?;
        let halt = matches!(outcome, Outcome::Stopped(_) | Outcome::Capped);
        summary.push((r.ticket.clone(), outcome));
        if halt {
            break;
        }
    }
    report(&ctx, &summary);
    Ok(())
}

fn report(ctx: &Ctx, summary: &[(String, Outcome)]) {
    if summary.is_empty() {
        ctx.say("Nothing to do: no ticket is `todo`.");
        return;
    }
    ctx.say(format!(
        "\nConductor: {} worker call(s) of {}",
        ctx.calls, ctx.max_calls
    ));
    for (id, o) in summary {
        let line = match o {
            Outcome::Done => format!("  ✅ {id} done — branch lore/{} is ready for a PR", id.to_lowercase()),
            Outcome::Blocked(why) => format!("  ⛔ {id} blocked: {why}"),
            Outcome::Parked(why) => format!("  🅿️  {id} parked: {why}"),
            Outcome::Stopped(why) => format!("  ⏹  {id} stopped: {why}"),
            Outcome::Capped => format!(
                "  ⏸  {id}: run-level call cap reached ({}); `lore conductor resume` continues",
                ctx.max_calls
            ),
        };
        ctx.say(line);
    }
}

/// Take one ticket as far as it can go.
fn process(ctx: &mut Ctx, id: &str) -> anyhow::Result<Outcome> {
    let p = ctx.p;
    let t = ticket(p, id)?;
    let mut r = match load_run(&p.uid, id) {
        Some(mut r) if !r.terminal() => {
            // Halted by STOP before this step: carry on from it.
            if let Some(step) = r.state.strip_prefix("stopped:") {
                r.state = step.to_string();
            }
            r
        }
        _ => {
            if !matches!(t.status, TicketStatus::Todo | TicketStatus::Inprogress) {
                anyhow::bail!(
                    "{} is {}; the conductor takes todo (or in-progress) tickets",
                    id,
                    t.status
                );
            }
            start(ctx, &t)?
        }
    };
    let wt = r.worktree.clone();
    let wp = Project {
        root: wt.clone(),
        ..p.clone()
    };

    loop {
        if let Some(o) = ctx.check_stop(&mut r)? {
            return Ok(o);
        }
        let t = ticket(p, id)?;
        match r.state.as_str() {
            "baseline" => {
                // red_then_green steps must fail before the builder touches anything.
                let rec = inspect::inspect(&wp, &t, &|_| {})?;
                inspect::write_record(&p.lore_dir, &rec)?;
                let green_already: Vec<&str> = t
                    .verify
                    .iter()
                    .filter(|v| v.expect == Expect::RedThenGreen)
                    .filter(|v| {
                        rec.checks
                            .iter()
                            .any(|c| c.kind == "verify" && c.name == v.name && c.ok)
                    })
                    .map(|v| v.name.as_str())
                    .collect();
                if !green_already.is_empty() {
                    let why = format!(
                        "red_then_green step(s) already pass before any change: {} — the test doesn't test the change",
                        green_already.join(", ")
                    );
                    return block(ctx, &mut r, &why);
                }
                ctx.say(format!("🔴 {id}: baseline inspect #{} is red, as it should be", rec.n));
                ctx.event(id, "baseline", "ok", format!("#{} red", rec.n));
                r.state = "building".into();
                save_run(&p.uid, &mut r)?;
            }
            "building" => {
                if ctx.calls >= ctx.max_calls {
                    return Ok(Outcome::Capped);
                }
                let brief = write_brief(ctx, &t, &r)?;
                ctx.say(format!(
                    "🔨 {id}: attempt {} — {} is building",
                    r.attempt, ctx.cfg.builder
                ));
                let res = call_worker(ctx, &ctx.cfg.builder.clone(), "builder", &t, &mut r, &brief, None)?;
                if res.timed_out {
                    ctx.event(id, "build", "timeout", format!("{} timed out", ctx.cfg.builder));
                    if let Some(o) = failed_attempt(ctx, &mut r, &format!("{} timed out (killed)", ctx.cfg.builder))? {
                        return Ok(o);
                    }
                    continue;
                }
                // Whatever the builder changed becomes one commit on the branch.
                git(&wt, &["add", "-A"])?;
                if git(&wt, &["status", "--porcelain"])?.trim().is_empty() {
                    ctx.event(id, "build", "empty", format!("exit {:?}, no changes", res.code));
                    if let Some(o) = failed_attempt(
                        ctx,
                        &mut r,
                        &format!("{} exited {:?} and changed nothing", ctx.cfg.builder, res.code),
                    )? {
                        return Ok(o);
                    }
                    continue;
                }
                let msg = format!(
                    "{}: {} (attempt {}, built by {} via lore conductor)",
                    t.id, t.name, r.attempt, ctx.cfg.builder
                );
                git(
                    &wt,
                    &[
                        "-c",
                        "user.name=lore conductor",
                        "-c",
                        "user.email=conductor@lore.local",
                        "commit",
                        "-qm",
                        &msg,
                    ],
                )?;
                ctx.event(id, "build", "ok", format!("attempt {} committed", r.attempt));
                r.state = "inspecting".into();
                save_run(&p.uid, &mut r)?;
            }
            "inspecting" => {
                let rec = inspect::inspect(&wp, &t, &|_| {})?;
                inspect::write_record(&p.lore_dir, &rec)?;
                ctx.event(id, "inspect", if rec.ok { "ok" } else { "red" }, format!("#{}", rec.n));
                if rec.ok {
                    ctx.say(format!("✅ {id}: inspect #{} green", rec.n));
                    r.state = "reviewing".into();
                    save_run(&p.uid, &mut r)?;
                } else {
                    let failed: Vec<String> = rec
                        .checks
                        .iter()
                        .filter(|c| !c.ok)
                        .map(|c| format!("{} — {}", c.name, last_line(&c.tail)))
                        .collect();
                    ctx.say(format!("❌ {id}: inspect #{} red: {}", rec.n, failed.join("; ")));
                    if let Some(o) =
                        failed_attempt(ctx, &mut r, &format!("inspect #{} red: {}", rec.n, failed.join("; ")))?
                    {
                        return Ok(o);
                    }
                }
            }
            "reviewing" => {
                if ctx.calls >= ctx.max_calls {
                    return Ok(Outcome::Capped);
                }
                let reviewer = ctx.cfg.reviewer.clone();
                if is_author(&t, &reviewer) {
                    return block(ctx, &mut r, &format!("reviewer {reviewer} is the ticket's assignee"));
                }
                let verdict_path = runs_dir(&p.uid).join(format!("{id}.verdict"));
                let _ = std::fs::remove_file(&verdict_path);
                let brief = write_review_brief(ctx, &t, &r, &verdict_path)?;
                ctx.say(format!("🔎 {id}: {reviewer} is reviewing"));
                let res = call_worker(ctx, &reviewer, "reviewer", &t, &mut r, &brief, Some(&verdict_path))?;
                let (approve, notes) = parse_verdict(&std::fs::read_to_string(&verdict_path).unwrap_or_default(), &res);
                let head = gate::current_head(&wt);
                with_ticket(p, id, |t| {
                    t.review = Some(Review {
                        reviewer: reviewer.clone(),
                        verdict: if approve { Verdict::Approve } else { Verdict::Changes },
                        at: chrono::Utc::now().to_rfc3339(),
                        head: head.clone(),
                        notes: Some(notes.clone()),
                    });
                    t.logs.push(log(
                        "reviewed",
                        &format!(
                            "{} by {}: {}",
                            if approve { "approved" } else { "changes" },
                            reviewer,
                            notes
                        ),
                    ));
                    if approve {
                        t.status = TicketStatus::Review;
                    }
                    Ok(())
                })?;
                ctx.event(id, "review", if approve { "approve" } else { "changes" }, notes.clone());
                if approve {
                    r.state = "gating".into();
                    save_run(&p.uid, &mut r)?;
                } else {
                    ctx.say(format!("↩️  {id}: changes requested — {notes}"));
                    if let Some(o) = failed_attempt(ctx, &mut r, &format!("review: {notes}"))? {
                        return Ok(o);
                    }
                }
            }
            "gating" => {
                let t = ticket(p, id)?;
                let open: Vec<&str> = t
                    .manual
                    .iter()
                    .filter(|m| m.approved_by.is_none())
                    .map(|m| m.text.as_str())
                    .collect();
                if !open.is_empty() {
                    let why = format!(
                        "needs a person to approve: {} — then `lore conductor approve {}`",
                        open.join("; "),
                        id
                    );
                    r.state = "parked".into();
                    r.detail = Some(why.clone());
                    save_run(&p.uid, &mut r)?;
                    with_ticket(p, id, |t| {
                        t.status = TicketStatus::Blocked;
                        t.logs.push(log("parked", &why));
                        Ok(())
                    })?;
                    ctx.event(id, "park", "needs-human", why.clone());
                    return Ok(Outcome::Parked(why));
                }
                return finish(ctx, &mut r, &wp);
            }
            other => anyhow::bail!("unknown run state '{}' for {}", other, id),
        }
    }
}

/// The done gate, evaluated in the worktree (its HEAD is what was inspected
/// and reviewed).
fn finish(ctx: &mut Ctx, r: &mut RunState, wp: &Project) -> anyhow::Result<Outcome> {
    let p = ctx.p;
    let id = r.ticket.clone();
    let t = ticket(p, &id)?;
    let blockers = done_blockers(&wp.root, &p.lore_dir, &t);
    if !blockers.is_empty() {
        return block(ctx, r, &format!("the done gate refused: {}", blockers.join("; ")));
    }
    let today = chrono::Local::now().date_naive().to_string();
    with_ticket(p, &id, |t| {
        t.status = TicketStatus::Done;
        t.completed_at = Some(today);
        t.logs
            .push(log("completed", &format!("by lore conductor; branch {}", r.branch)));
        Ok(())
    })?;
    r.state = "done".into();
    r.detail = Some(format!("branch {} at {}", r.branch, gate::current_head(&wp.root)));
    save_run(&p.uid, r)?;
    ctx.event(&id, "done", "ok", r.detail.clone().unwrap_or_default());
    ctx.say(format!("🏁 {id}: done on {}", r.branch));
    Ok(Outcome::Done)
}

/// One attempt failed. Another one, or blocked when they're used up.
fn failed_attempt(ctx: &mut Ctx, r: &mut RunState, why: &str) -> anyhow::Result<Option<Outcome>> {
    let p = ctx.p;
    let (attempts, max) = with_ticket(p, &r.ticket, |t| {
        t.attempts += 1;
        t.logs.push(log("attempt_failed", why));
        if !matches!(t.status, TicketStatus::Inprogress) {
            t.status = TicketStatus::Inprogress;
        }
        Ok((t.attempts, t.max_attempts()))
    })?;
    if attempts >= max {
        return Ok(Some(block(
            ctx,
            r,
            &format!("{attempts} of {max} attempts used; last: {why}"),
        )?));
    }
    r.attempt = attempts + 1;
    r.state = "building".into();
    r.detail = Some(why.to_string());
    save_run(&p.uid, r)?;
    Ok(None)
}

fn block(ctx: &Ctx, r: &mut RunState, why: &str) -> anyhow::Result<Outcome> {
    let p = ctx.p;
    with_ticket(p, &r.ticket, |t| {
        t.status = TicketStatus::Blocked;
        t.logs.push(log("blocked", why));
        Ok(())
    })?;
    r.state = "blocked".into();
    r.detail = Some(why.to_string());
    save_run(&p.uid, r)?;
    ctx.event(&r.ticket, "block", "blocked", why);
    ctx.say(format!("⛔ {}: blocked — {}", r.ticket, why));
    Ok(Outcome::Blocked(why.to_string()))
}

/// Start a ticket: worktree + branch, status inprogress, protect baseline.
fn start(ctx: &Ctx, t: &Ticket) -> anyhow::Result<RunState> {
    let p = ctx.p;
    let base = gate::current_head(&p.root);
    if base == "none" {
        anyhow::bail!(
            "{} isn't a git repo with a commit; the conductor works in git worktrees",
            p.root
        );
    }
    let branch = format!("lore/{}", t.id.to_lowercase());
    let wt = PathBuf::from(format!(
        "{}/.lore/worktrees/{}/{}",
        std::env::var("HOME").unwrap_or_default(),
        &p.uid[..p.uid.len().min(8)],
        t.id
    ));
    if !wt.exists() {
        std::fs::create_dir_all(wt.parent().unwrap())?;
        let branch_exists = git(
            &p.root,
            &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
        )
        .is_ok();
        let wts = wt.to_string_lossy().to_string();
        if branch_exists {
            git(&p.root, &["worktree", "add", "-q", &wts, &branch])?;
        } else {
            git(&p.root, &["worktree", "add", "-q", "-b", &branch, &wts, &base])?;
        }
    }
    let wts = std::fs::canonicalize(&wt)?.to_string_lossy().to_string();
    let builder = ctx.cfg.builder.clone();
    let has_red = t.verify.iter().any(|v| v.expect == Expect::RedThenGreen);
    with_ticket(p, &t.id, |t| {
        gate::check_transition(&t.id, &t.status, &TicketStatus::Inprogress)?;
        t.status = TicketStatus::Inprogress;
        t.assigned_to = Some(builder.clone());
        t.started_at
            .get_or_insert_with(|| chrono::Local::now().date_naive().to_string());
        t.started_head.get_or_insert_with(|| base.clone());
        if !t.protect.is_empty() && t.protect_baseline.is_none() {
            t.protect_baseline = Some(gate::protect_hash(&wts, &t.protect));
        }
        t.logs
            .push(log("started", &format!("{builder} via lore conductor in {wts}")));
        Ok(())
    })?;
    let now = chrono::Utc::now().to_rfc3339();
    let mut r = RunState {
        ticket: t.id.clone(),
        state: if has_red { "baseline".into() } else { "building".into() },
        attempt: t.attempts + 1,
        worker: builder,
        worktree: wts,
        branch,
        base,
        pid: None,
        started: now.clone(),
        updated: now,
        detail: None,
    };
    save_run(&p.uid, &mut r)?;
    ctx.event(&t.id, "start", "ok", format!("worktree {} on {}", r.worktree, r.branch));
    Ok(r)
}

fn call_worker(
    ctx: &mut Ctx,
    worker: &str,
    role: &str,
    t: &Ticket,
    r: &mut RunState,
    brief: &Path,
    verdict: Option<&Path>,
) -> anyhow::Result<proc::ProcResult> {
    let w = ctx
        .cfg
        .workers
        .get(worker)
        .ok_or_else(|| anyhow::anyhow!("no worker '{}'", worker))?
        .clone();
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let verdict_s = verdict.map(|v| v.to_string_lossy().to_string()).unwrap_or_default();
    let cmd = w
        .cmd
        .replace("{brief}", &q(&brief.to_string_lossy()))
        .replace("{worktree}", &q(&r.worktree))
        .replace("{ticket}", &q(&t.id))
        .replace("{verdict}", &q(&verdict_s))
        .replace("{attempt}", &r.attempt.to_string())
        .replace("{role}", role);
    // Exported too, so a worker script needn't take arguments.
    let script = format!(
        "export LORE_BRIEF={} LORE_WORKTREE={} LORE_TICKET={} LORE_VERDICT={} LORE_ATTEMPT={} LORE_ROLE={}\n{}",
        q(&brief.to_string_lossy()),
        q(&r.worktree),
        q(&t.id),
        q(&verdict_s),
        r.attempt,
        role,
        cmd
    );
    ctx.calls += 1;
    r.worker = worker.to_string();
    save_run(&ctx.p.uid, r)?;
    let res = proc::run(&r.worktree, "sh", &["-c", &script], Duration::from_secs(w.timeout_secs))
        .map_err(|e| anyhow::anyhow!(e))?;
    let log_path = runs_dir(&ctx.p.uid).join(format!("{}.{}.{}.log", t.id, role, r.attempt));
    atomic_write(&log_path, res.output.as_bytes())?;
    Ok(res)
}

/// First line of the verdict file: `approve`, or `changes: <notes>`. Anything
/// else — including no file — is a request for changes.
fn parse_verdict(text: &str, res: &proc::ProcResult) -> (bool, String) {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let lower = first.to_lowercase();
    if lower == "approve" || lower.starts_with("approve:") || lower.starts_with("approve ") {
        let notes = first
            .split_once(':')
            .map(|(_, n)| n.trim().to_string())
            .unwrap_or_default();
        return (true, if notes.is_empty() { "approved".into() } else { notes });
    }
    if let Some(n) = first
        .split_once(':')
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("changes"))
        .map(|(_, n)| n.trim())
    {
        return (false, n.to_string());
    }
    if res.timed_out {
        return (false, "the reviewer timed out without a verdict".into());
    }
    (
        false,
        if first.is_empty() {
            "the reviewer wrote no verdict".into()
        } else {
            format!("unreadable verdict: {first}")
        },
    )
}

fn last_line(s: &str) -> &str {
    s.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim()
}

// ─── Briefs ─────────────────────────────────────────────────────────────────

/// The builder's brief is the work packet (packet.rs) for the worktree, plus
/// the conductor's own rules.
fn write_brief(ctx: &Ctx, t: &Ticket, r: &RunState) -> anyhow::Result<PathBuf> {
    let p = ctx.p;
    let wp = Project {
        root: r.worktree.clone(),
        ..p.clone()
    };
    let shell = ctx.cfg.workers.get(&ctx.cfg.builder).is_some_and(|w| w.shell);
    let opts = crate::packet::PacketOptions {
        shell,
        extra_rules: vec![
            format!("Attempt {} of {}.", r.attempt, t.max_attempts()),
            "Do not commit, push or switch branches: lore commits your changes on this ticket's branch.".into(),
        ],
        ..Default::default()
    };
    let b = crate::packet::build(&wp, t, &opts);
    let path = runs_dir(&p.uid).join(format!("{}.brief.md", t.id));
    atomic_write(&path, b.as_bytes())?;
    Ok(path)
}

fn write_review_brief(ctx: &Ctx, t: &Ticket, r: &RunState, verdict: &Path) -> anyhow::Result<PathBuf> {
    let diff = git(&r.worktree, &["diff", &format!("{}..HEAD", r.base)]).unwrap_or_default();
    let mut b = format!(
        "# Review: {} — {}\n\nYou are the independent reviewer. You did not write this change.\n\
         Repository root: {}\n\n## Task the builder was given\n{}\n",
        t.id,
        t.name,
        r.worktree,
        if t.description.trim().is_empty() {
            &t.name
        } else {
            &t.description
        }
    );
    if !t.verify.is_empty() {
        b.push_str("\n## Checks (already green in lore inspect)\n");
        for v in &t.verify {
            b.push_str(&format!("- {}: `{}`\n", v.name, v.cmd));
        }
    }
    b.push_str(&format!(
        "\n## Your verdict\nWrite ONE line to {}:\n- `approve` (optionally `approve: <note>`), or\n- `changes: <what must change>`\n\
         Anything else counts as changes.\n\n## Diff ({}..HEAD)\n```diff\n{}\n```\n",
        verdict.display(),
        &r.base[..r.base.len().min(8)],
        diff.trim_end()
    ));
    let path = runs_dir(&ctx.p.uid).join(format!("{}.review.md", t.id));
    atomic_write(&path, b.as_bytes())?;
    Ok(path)
}

// ─── next / status / stop / approve ────────────────────────────────────────

pub fn cmd_next() -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    match next_ticket(&p)? {
        Some(t) => println!("{}  [{}] {}", t.id, t.priority, t.name),
        None => println!("No ticket is `todo`."),
    }
    Ok(())
}

pub fn cmd_status(json: bool) -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    let runs = load_runs(&p.uid);
    if json {
        println!("{}", serde_json::to_string_pretty(&runs)?);
        return Ok(());
    }
    if let Some(f) = stopped(&p.uid) {
        println!(
            "⏹  STOP is set ({}) — `lore conductor stop --clear` lifts it",
            f.display()
        );
    }
    if runs.is_empty() {
        println!("No conductor runs for {}.", p.name);
    }
    for r in runs {
        println!(
            "{}  {:<12} attempt {}  {}  {}{}",
            r.ticket,
            r.state,
            r.attempt,
            r.branch,
            r.updated.get(..19).unwrap_or(&r.updated),
            r.detail.map(|d| format!("\n    {d}")).unwrap_or_default()
        );
    }
    Ok(())
}

pub fn cmd_stop(clear: bool, all: bool) -> anyhow::Result<()> {
    let uid = if all {
        None
    } else {
        Some(
            Project::resolve(None)
                .map_err(|_| anyhow::anyhow!("not inside a lore project; use --all for every project"))?
                .uid,
        )
    };
    let target = set_stop(uid.as_deref(), clear)?;
    if clear {
        println!("STOP cleared ({})", target.display());
    } else {
        println!("STOP set ({}): runs halt before their next step", target.display());
    }
    Ok(())
}

/// What approving a ticket's manual items led to.
#[derive(Debug, Serialize)]
pub struct Approval {
    pub approved: usize,
    pub done: bool,
    /// Why it isn't done yet, when it isn't.
    pub blockers: Vec<String>,
}

/// Approve every open manual item on `id`, then try the gate — in the
/// ticket's conductor worktree if it has one, else the project.
pub fn approve(p: &Project, id: &str, by: &str) -> anyhow::Result<Approval> {
    let now = chrono::Utc::now().to_rfc3339();
    let approved = with_ticket(p, id, |t| {
        let mut n = 0;
        for m in t.manual.iter_mut().filter(|m| m.approved_by.is_none()) {
            m.approved_by = Some(by.to_string());
            m.approved_at = Some(now.clone());
            n += 1;
        }
        if n > 0 {
            t.logs.push(log("manual_approved", &format!("{n} item(s) by {by}")));
        }
        if t.status == TicketStatus::Blocked && t.review.as_ref().is_some_and(|r| r.verdict == Verdict::Approve) {
            t.status = TicketStatus::Review;
        }
        Ok(n)
    })?;
    let run = load_run(&p.uid, id);
    let root = run
        .as_ref()
        .map(|r| r.worktree.clone())
        .unwrap_or_else(|| p.root.clone());
    let t = ticket(p, id)?;
    if !matches!(t.status, TicketStatus::Review | TicketStatus::Inprogress) {
        return Ok(Approval {
            approved,
            done: false,
            blockers: vec![format!("{} is {}", id, t.status)],
        });
    }
    let blockers = done_blockers(&root, &p.lore_dir, &t);
    if !blockers.is_empty() {
        return Ok(Approval {
            approved,
            done: false,
            blockers,
        });
    }
    let today = chrono::Local::now().date_naive().to_string();
    with_ticket(p, id, |t| {
        t.status = TicketStatus::Done;
        t.completed_at = Some(today);
        t.logs.push(log("completed", &format!("after manual approval by {by}")));
        Ok(())
    })?;
    if let Some(mut r) = run {
        r.state = "done".into();
        r.detail = Some(format!("manual items approved by {by}"));
        save_run(&p.uid, &mut r)?;
    }
    Ok(Approval {
        approved,
        done: true,
        blockers: Vec::new(),
    })
}

pub fn cmd_approve(id: &str, by: &str) -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    events::note_ticket(id);
    events::note_actor(by);
    let a = approve(&p, id, by)?;
    if a.done {
        println!(
            "🏁 {id}: {} manual item(s) approved by {by}; the gate passed — done",
            a.approved
        );
        Ok(())
    } else {
        anyhow::bail!(
            "{id}: {} item(s) approved, but it can't close yet:\n  - {}",
            a.approved,
            a.blockers.join("\n  - ")
        )
    }
}

/// Set or lift STOP for one project (`Some(uid)`) or for everything (`None`).
pub fn set_stop(uid: Option<&str>, clear: bool) -> anyhow::Result<PathBuf> {
    let target = match uid {
        Some(uid) => runs_dir(uid).join("STOP"),
        None => PathBuf::from(format!("{}/.lore/STOP", std::env::var("HOME").unwrap_or_default())),
    };
    if clear {
        let _ = std::fs::remove_file(&target);
    } else {
        atomic_write(
            &target,
            format!("stopped at {}\n", chrono::Utc::now().to_rfc3339()).as_bytes(),
        )?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn res() -> proc::ProcResult {
        proc::ProcResult {
            code: Some(0),
            timed_out: false,
            output: String::new(),
            duration_ms: 0,
        }
    }

    #[test]
    fn verdicts() {
        assert_eq!(parse_verdict("approve\n", &res()), (true, "approved".into()));
        assert_eq!(parse_verdict("\n  APPROVE: tidy\n", &res()), (true, "tidy".into()));
        assert_eq!(
            parse_verdict("changes: add a test", &res()),
            (false, "add a test".into())
        );
        assert!(!parse_verdict("", &res()).0);
        assert!(
            !parse_verdict("looks fine to me", &res()).0,
            "only an explicit approve approves"
        );
        assert!(!parse_verdict("approved!", &res()).0);
    }
}
