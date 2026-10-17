// The gated ticket commands (LOR-3): done, review, approve, and the gate
// fields on add/edit. The rules themselves live in gate.rs.

use crate::commands::{make_log, with_ticket};
use crate::events;
use crate::gate::{self, check_transition, done_blockers, is_author};
use crate::models::*;
use crate::project::Project;

/// Gate fields from `ticket add` / `ticket edit` flags.
#[derive(Debug, Default, Clone)]
pub struct GateEdit {
    /// `"name: command"`, appended.
    pub verify: Vec<String>,
    /// Same, but expected red then green.
    pub verify_red: Vec<String>,
    pub verify_cwd: Option<String>,
    pub verify_timeout: Option<u64>,
    /// Comma-separated globs; replaces the list and re-baselines.
    pub protect: Option<String>,
    /// Appended manual items.
    pub manual: Vec<String>,
    pub max_attempts: Option<u32>,
    pub clear_verify: bool,
    pub clear_manual: bool,
}

impl GateEdit {
    pub fn apply(&self, root: &str, t: &mut Ticket) -> anyhow::Result<()> {
        if self.clear_verify {
            t.verify.clear();
            t.logs.push(make_log("verify_cleared", None));
        }
        for (spec, expect) in self
            .verify
            .iter()
            .map(|s| (s, Expect::Pass))
            .chain(self.verify_red.iter().map(|s| (s, Expect::RedThenGreen)))
        {
            let (name, cmd) = spec
                .split_once(':')
                .map(|(n, c)| (n.trim(), c.trim()))
                .filter(|(n, c)| !n.is_empty() && !c.is_empty())
                .ok_or_else(|| anyhow::anyhow!("--verify takes \"name: command\", got {:?}", spec))?;
            if t.verify.iter().any(|v| v.name == name) {
                anyhow::bail!(
                    "{} already has a verify step named '{}' (--clear-verify to start over)",
                    t.id,
                    name
                );
            }
            t.verify.push(VerifyStep {
                name: name.to_string(),
                cmd: cmd.to_string(),
                cwd: self.verify_cwd.clone(),
                timeout_secs: self.verify_timeout.unwrap_or(600),
                expect,
            });
            t.logs.push(make_log("verify_added", Some(name)));
        }
        if let Some(globs) = &self.protect {
            t.protect = globs
                .split(',')
                .map(|g| g.trim().to_string())
                .filter(|g| !g.is_empty())
                .collect();
            // Setting the list is the planner's act: what's there now is the baseline.
            t.protect_baseline = (!t.protect.is_empty()).then(|| gate::protect_hash(root, &t.protect));
            t.logs.push(make_log("protect_set", Some(&t.protect.join(", "))));
        }
        if self.clear_manual {
            t.manual.clear();
        }
        for m in &self.manual {
            t.manual.push(ManualItem {
                text: m.clone(),
                approved_by: None,
                approved_at: None,
            });
        }
        if let Some(n) = self.max_attempts {
            t.max_attempts = n;
        }
        Ok(())
    }
}

// ─── done ───────────────────────────────────────────────────────────────────

pub fn cmd_ticket_done(
    session_arg: Option<&str>,
    ticket_id: &str,
    force: bool,
    reason: Option<&str>,
) -> anyhow::Result<()> {
    let p = Project::resolve(session_arg)?;
    let today = chrono::Local::now().date_naive().to_string();
    if force && reason.map(str::trim).unwrap_or("").is_empty() {
        anyhow::bail!("--force needs --reason \"why the gate is being skipped\"");
    }

    let skipped = with_ticket(&p, &p.shorthand, &p.uid, ticket_id, |t| {
        check_transition(&t.id, &t.status, &TicketStatus::Done)?;
        let blockers = done_blockers(&p.root, &p.lore_dir, t);
        if !blockers.is_empty() && !force {
            anyhow::bail!(
                "{} can't be done yet:\n  - {}\n(`lore ticket show {}` has the details)",
                t.id,
                blockers.join("\n  - "),
                t.id
            );
        }
        t.status = TicketStatus::Done;
        t.completed_at = Some(today.clone());
        if blockers.is_empty() {
            t.logs.push(make_log("completed", None));
        } else {
            let detail = format!(
                "FORCED by {}: {} — skipped: {}",
                events::default_actor(),
                reason.unwrap_or(""),
                blockers.join("; ")
            );
            t.logs.push(make_log("forced", Some(&detail)));
        }
        Ok(blockers)
    })?;

    // End-of-slice write-back (LOR-16): advice, never a blocker.
    let gaps = load_ticket_file(&p.ticket_path, &p.shorthand)
        .ok()
        .and_then(|tf| tf.tickets.into_iter().find(|t| t.id == ticket_id))
        .map(|t| crate::doctor::writeback_gaps(&p, &t))
        .unwrap_or_default();
    if !gaps.is_empty() {
        eprintln!(
            "📝 While {} was open, these weren't updated: {}",
            ticket_id,
            gaps.join(", ")
        );
        eprintln!("   Write back before the session ends (lore skill: Ending a session).");
    }

    if skipped.is_empty() {
        println!("Completed ticket {}", ticket_id);
    } else {
        events::note_result("forced");
        events::note_detail(format!("{} — skipped: {}", reason.unwrap_or(""), skipped.join("; ")));
        eprintln!("⚠️  FORCED {} past {} gate check(s):", ticket_id, skipped.len());
        for b in &skipped {
            eprintln!("   - {}", b);
        }
        println!("Completed ticket {} (forced)", ticket_id);
    }
    Ok(())
}

// ─── review ─────────────────────────────────────────────────────────────────

pub fn cmd_ticket_review(
    session_arg: Option<&str>,
    ticket_id: &str,
    reviewer: &str,
    approve: bool,
    notes: Option<&str>,
) -> anyhow::Result<()> {
    let p = Project::resolve(session_arg)?;
    let head = gate::current_head(&p.root);
    events::note_actor(reviewer);
    let verdict = if approve { Verdict::Approve } else { Verdict::Changes };
    events::note_detail(format!("{:?}{}", verdict, notes.map(|n| format!(": {n}")).unwrap_or_default()).to_lowercase());

    let (status, attempts, max) = with_ticket(&p, &p.shorthand, &p.uid, ticket_id, |t| {
        if !matches!(t.status, TicketStatus::Inprogress | TicketStatus::Review) {
            anyhow::bail!(
                "{} is {}; only a ticket in progress or in review can be reviewed",
                t.id,
                t.status
            );
        }
        if is_author(t, reviewer) {
            anyhow::bail!(
                "{} is assigned to {}, who can't review their own work — reviewer must be someone else",
                t.id,
                reviewer
            );
        }
        t.review = Some(Review {
            reviewer: reviewer.to_string(),
            verdict,
            at: chrono::Utc::now().to_rfc3339(),
            head: head.clone(),
            notes: notes.map(str::to_string),
        });
        let detail = format!(
            "{} by {}{}",
            if approve { "approved" } else { "changes" },
            reviewer,
            notes.map(|n| format!(": {n}")).unwrap_or_default()
        );
        t.logs.push(make_log("reviewed", Some(&detail)));
        if approve {
            t.status = TicketStatus::Review;
        } else {
            t.attempts += 1;
            if t.attempts >= t.max_attempts() {
                t.status = TicketStatus::Blocked;
                t.logs.push(make_log(
                    "blocked",
                    Some(&format!(
                        "{} of {} attempts used — needs a human",
                        t.attempts,
                        t.max_attempts()
                    )),
                ));
            } else {
                t.status = TicketStatus::Inprogress;
            }
        }
        Ok((t.status.clone(), t.attempts, t.max_attempts()))
    })?;

    match status {
        TicketStatus::Review => println!(
            "{} approved by {} (status -> review); `lore ticket done {}` runs the gate",
            ticket_id, reviewer, ticket_id
        ),
        TicketStatus::Blocked => println!(
            "{}: changes requested; {} of {} attempts used, so it's blocked for a human",
            ticket_id, attempts, max
        ),
        _ => println!(
            "{}: changes requested by {} (attempt {} of {})",
            ticket_id, reviewer, attempts, max
        ),
    }
    Ok(())
}

// ─── approve manual items ──────────────────────────────────────────────────

pub fn cmd_ticket_approve(session_arg: Option<&str>, ticket_id: &str, items: &[usize], by: &str) -> anyhow::Result<()> {
    let p = Project::resolve(session_arg)?;
    events::note_actor(by);
    let now = chrono::Utc::now().to_rfc3339();
    let approved = with_ticket(&p, &p.shorthand, &p.uid, ticket_id, |t| {
        if t.manual.is_empty() {
            anyhow::bail!("{} has no manual items", t.id);
        }
        let chosen: Vec<usize> = if items.is_empty() {
            (0..t.manual.len())
                .filter(|i| t.manual[*i].approved_by.is_none())
                .collect()
        } else {
            for i in items {
                if *i == 0 || *i > t.manual.len() {
                    anyhow::bail!("{} has manual items 1..={}, not {}", t.id, t.manual.len(), i);
                }
            }
            items.iter().map(|i| i - 1).collect()
        };
        let mut texts = Vec::new();
        for i in chosen {
            let m = &mut t.manual[i];
            m.approved_by = Some(by.to_string());
            m.approved_at = Some(now.clone());
            texts.push(m.text.clone());
            t.logs.push(make_log(
                "manual_approved",
                Some(&format!("{} by {}", t.manual[i].text, by)),
            ));
        }
        Ok(texts)
    })?;
    events::note_detail(approved.join("; "));
    println!("Approved {} manual item(s) on {}", approved.len(), ticket_id);
    Ok(())
}

// ─── show: the gate part ───────────────────────────────────────────────────

pub fn print_gate(p: &Project, t: &Ticket) {
    if !t.verify.is_empty() {
        println!("  Verify:");
        for v in &t.verify {
            let red = if v.expect == Expect::RedThenGreen {
                "  (red then green)"
            } else {
                ""
            };
            println!(
                "    - {}: {}{}{}",
                v.name,
                v.cmd,
                v.cwd.as_deref().map(|c| format!("  [in {c}]")).unwrap_or_default(),
                red
            );
        }
    }
    if !t.protect.is_empty() {
        println!("  Protect:     {}", t.protect.join(", "));
    }
    if !t.manual.is_empty() {
        println!("  Manual:");
        for (i, m) in t.manual.iter().enumerate() {
            match &m.approved_by {
                Some(by) => println!("    {}. ✅ {} (approved by {})", i + 1, m.text, by),
                None => println!("    {}. ⏳ {}", i + 1, m.text),
            }
        }
    }
    if t.attempts > 0 {
        println!("  Attempts:    {} of {}", t.attempts, t.max_attempts());
    }
    if let Some(r) = &t.review {
        println!(
            "  Review:      {:?} by {} at {}",
            r.verdict,
            r.reviewer,
            r.head.get(..8).unwrap_or(&r.head)
        );
    }
    let records = gate::load_records(&p.lore_dir, &t.id);
    if let Some(r) = records.last() {
        println!(
            "  Inspect:     #{} {} at {}",
            r.n,
            if r.ok { "green" } else { "red" },
            r.head.get(..8).unwrap_or(&r.head)
        );
    }
    if t.status != TicketStatus::Done && matches!(t.status, TicketStatus::Inprogress | TicketStatus::Review) {
        let blockers = done_blockers(&p.root, &p.lore_dir, t);
        if blockers.is_empty() {
            println!("  Gate:        ✅ ready for `lore ticket done {}`", t.id);
        } else {
            println!("  Gate:        not ready");
            for b in blockers {
                println!("    - {}", b);
            }
        }
    }
}
