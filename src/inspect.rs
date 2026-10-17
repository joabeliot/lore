// `lore inspect` (ADR 0001 D1; findings F1, F3; LOR-4).
//
// Runs every check for a ticket and writes what happened to
// lore/workspace/inspect/<ticket>/<n>.json: HEAD, uncommitted files, the
// protected-file hash, and each check's exit code, duration and output tail.
// The done gate (gate.rs) reads those records — so "it passed" is a file,
// not a claim.
//
// Checks, in order:
//   context   every context file the ticket names exists
//   workdir   the project directory exists
//   git       it's a git repo (the gate needs a HEAD to pin results to)
//   build     the project's own build + tests, detected from its files:
//               Cargo.toml → cargo build, cargo test
//               package.json → npm run build / npm test (only scripts that exist)
//               pubspec.yaml → flutter analyze + test (dart for non-Flutter packages)
//               wrangler.toml|json|jsonc → wrangler deploy --dry-run (builds, never deploys)
//   verify    each of the ticket's verify steps (`sh -c`), with its own timeout
//   linked    for each feature doc listing the ticket: its flows exist, its
//             checks pass (contracts.rs, LOR-11)
//
// Before, a project with no Cargo.toml or package.json printed "No build
// system detected, skipping" and passed (F1). Now nothing to run is a red
// check: give the ticket verify steps. Uncommitted changes don't fail an
// inspect (builders inspect work in progress), but they're recorded, and the
// gate won't close a ticket on a dirty record.

use crate::gate::{self, CheckRecord, InspectRecord};
use crate::models::{load_ticket_file, Ticket};
use crate::proc;
use crate::project::Project;
use crate::store::atomic_write;
use std::path::Path;
use std::time::Duration;

const BUILD_TIMEOUT: Duration = Duration::from_secs(900);

pub fn cmd_inspect(session_arg: Option<&str>, ticket_id: &str, json: bool) -> anyhow::Result<()> {
    let p = Project::resolve(session_arg)?;
    crate::events::note_ticket(ticket_id);
    let tf = load_ticket_file(&p.ticket_path, &p.shorthand)?;
    let ticket = tf
        .tickets
        .iter()
        .find(|t| t.id == ticket_id)
        .ok_or_else(|| anyhow::anyhow!("Ticket '{}' not found in session {}", ticket_id, p.uid))?
        .clone();

    let say = |s: String| {
        if !json {
            println!("{s}");
        }
    };
    say(format!("🔍 Inspecting {} in project '{}'", ticket.id, p.name));
    say(format!("   Working dir: {}\n", p.root));

    let record = inspect(&p, &ticket, &|line| say(line))?;
    let path = write_record(&p.lore_dir, &record)?;
    crate::events::note_detail(format!(
        "#{} {} at {}",
        record.n,
        if record.ok { "green" } else { "red" },
        record.head.get(..8).unwrap_or(&record.head)
    ));

    if json {
        println!("{}", serde_json::to_string_pretty(&record)?);
    } else {
        if !record.dirty.is_empty() {
            println!(
                "⚠️  {} uncommitted file(s) outside lore/ — fine for a check, but `ticket done` needs a clean inspect",
                record.dirty.len()
            );
        }
        println!("📝 Record #{} → {}", record.n, path.display());
        println!(
            "{}",
            if record.ok {
                "✅ All checks passed."
            } else {
                "❌ Some checks failed."
            }
        );
    }
    if record.ok {
        Ok(())
    } else {
        let failed: Vec<&str> = record
            .checks
            .iter()
            .filter(|c| !c.ok)
            .map(|c| c.name.as_str())
            .collect();
        anyhow::bail!("inspect #{} of {} is red: {}", record.n, ticket.id, failed.join(", "))
    }
}

/// Run every check and build the record (not yet written).
pub fn inspect(p: &Project, t: &Ticket, say: &dyn Fn(String)) -> anyhow::Result<InspectRecord> {
    let mut checks: Vec<CheckRecord> = Vec::new();
    let mut push = |c: CheckRecord, say: &dyn Fn(String)| {
        let mark = if c.ok { "✅" } else { "❌" };
        say(format!(
            "   {} {}{}",
            mark,
            c.name,
            if c.ok {
                String::new()
            } else {
                format!(" — {}", first_line(&c.tail))
            }
        ));
        if !c.ok {
            for l in c.tail.lines().rev().take(12).collect::<Vec<_>>().into_iter().rev() {
                say(format!("      {l}"));
            }
        }
        checks.push(c);
    };

    // context
    say("📄 Context files:".into());
    if t.context.is_empty() {
        say("   (no context files set)".into());
    }
    for ctx in &t.context {
        let exists = Path::new(&p.lore_dir).join(ctx).exists();
        push(
            simple(
                &format!("context {ctx}"),
                "context",
                exists,
                if exists { "" } else { "not found" },
            ),
            say,
        );
    }

    // workdir + git
    say("\n📦 Project:".into());
    let root_ok = Path::new(&p.root).is_dir();
    push(
        simple(
            "working directory",
            "workdir",
            root_ok,
            if root_ok { "" } else { "does not exist" },
        ),
        say,
    );
    let head = gate::current_head(&p.root);
    let is_git = head != "none";
    push(
        simple(
            "git repo",
            "git",
            is_git,
            if is_git {
                ""
            } else {
                "not a git repository (or no commits): the gate pins results to a HEAD"
            },
        ),
        say,
    );
    let dirty = if is_git { gate::dirty_files(&p.root) } else { Vec::new() };

    // build
    if root_ok {
        say("\n🏗️  Build:".into());
        let plan = build_plan(&p.root);
        if plan.is_empty() && t.verify.is_empty() {
            push(
                simple(
                    "build",
                    "build",
                    false,
                    "no build system detected (Cargo.toml, package.json, pubspec.yaml, wrangler.toml) and the ticket has no verify steps — nothing would be checked; add one with `lore ticket edit <ID> --verify \"name: command\"`",
                ),
                say,
            );
        } else if plan.is_empty() {
            say("   (no build system detected — the verify steps are the check)".into());
        }
        for (name, program, args) in plan {
            say(format!("   … {name}"));
            push(run_check(&name, "build", &p.root, &program, &args, BUILD_TIMEOUT), say);
        }

        // verify
        if !t.verify.is_empty() {
            say("\n🧪 Verify steps:".into());
        }
        for v in &t.verify {
            let cwd = match &v.cwd {
                Some(c) => Path::new(&p.root).join(c).to_string_lossy().to_string(),
                None => p.root.clone(),
            };
            say(format!("   … {}: {}", v.name, v.cmd));
            push(
                run_check(
                    &v.name,
                    "verify",
                    &cwd,
                    "sh",
                    &["-c".to_string(), v.cmd.clone()],
                    Duration::from_secs(v.timeout_secs),
                ),
                say,
            );
        }

        // linked: the contracts (feature docs) that list this ticket (LOR-11)
        let run = |name: &str, cmd: &str, cwd: &str| {
            say(format!("   … {name}: {cmd}"));
            run_check(
                name,
                "linked",
                cwd,
                "sh",
                &["-c".to_string(), cmd.to_string()],
                Duration::from_secs(600),
            )
        };
        let linked = crate::contracts::linked_checks(p, &t.id, &run);
        if !linked.is_empty() {
            say("\n📜 Contract checks:".into());
        }
        for c in linked {
            push(c, say);
        }
    }

    let existing = gate::load_records(&p.lore_dir, &t.id);
    let ok = checks.iter().all(|c| c.ok);
    Ok(InspectRecord {
        n: existing.last().map(|r| r.n + 1).unwrap_or(1),
        ticket: t.id.clone(),
        at: chrono::Utc::now().to_rfc3339(),
        head,
        dirty,
        protect_hash: gate::protect_hash(&p.root, &t.protect),
        ok,
        checks,
    })
}

pub fn write_record(lore_dir: &str, r: &InspectRecord) -> anyhow::Result<std::path::PathBuf> {
    let path = gate::records_dir(lore_dir, &r.ticket).join(format!("{}.json", r.n));
    atomic_write(&path, serde_json::to_string_pretty(r)?.as_bytes())?;
    Ok(path)
}

/// What the project's own files say to build and test, as (name, program, args).
pub fn build_plan(root: &str) -> Vec<(String, String, Vec<String>)> {
    let has = |f: &str| Path::new(root).join(f).exists();
    let mut plan: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut step = |name: &str, program: &str, args: &[&str]| {
        plan.push((
            name.to_string(),
            program.to_string(),
            args.iter().map(|a| a.to_string()).collect(),
        ));
    };
    if has("Cargo.toml") {
        step("cargo build", "cargo", &["build"]);
        step("cargo test", "cargo", &["test"]);
    }
    if has("package.json") {
        let scripts = std::fs::read_to_string(Path::new(root).join("package.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v.get("scripts").cloned())
            .unwrap_or_default();
        if scripts.get("build").is_some() {
            step("npm run build", "npm", &["run", "build"]);
        }
        if scripts.get("test").is_some() {
            step("npm test", "npm", &["test"]);
        }
    }
    if has("pubspec.yaml") {
        let pubspec = std::fs::read_to_string(Path::new(root).join("pubspec.yaml")).unwrap_or_default();
        let flutter =
            pubspec.lines().any(|l| l.trim_start().starts_with("sdk: flutter")) || pubspec.contains("\nflutter:");
        let tool = if flutter { "flutter" } else { "dart" };
        step(&format!("{tool} analyze"), tool, &["analyze"]);
        if has("test") {
            step(&format!("{tool} test"), tool, &["test"]);
        }
    }
    if has("wrangler.toml") || has("wrangler.json") || has("wrangler.jsonc") {
        let out = std::env::temp_dir().join(format!("lore-wrangler-{}", std::process::id()));
        step(
            "wrangler dry-run",
            "npx",
            &[
                "--yes",
                "wrangler",
                "deploy",
                "--dry-run",
                "--outdir",
                &out.to_string_lossy(),
            ],
        );
    }
    plan
}

fn run_check(name: &str, kind: &str, cwd: &str, program: &str, args: &[String], timeout: Duration) -> CheckRecord {
    let argv: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    match proc::run(cwd, program, &argv, timeout) {
        Ok(r) => CheckRecord {
            name: name.to_string(),
            kind: kind.to_string(),
            ok: r.success(),
            code: r.code,
            timed_out: r.timed_out,
            duration_ms: r.duration_ms,
            tail: if r.timed_out {
                format!("timed out after {}s\n{}", timeout.as_secs(), r.tail(40))
            } else {
                r.tail(40)
            },
        },
        Err(e) => simple(name, kind, false, &e),
    }
}

fn simple(name: &str, kind: &str, ok: bool, why: &str) -> CheckRecord {
    CheckRecord {
        name: name.to_string(),
        kind: kind.to_string(),
        ok,
        code: None,
        timed_out: false,
        duration_ms: 0,
        tail: why.to_string(),
    }
}

fn first_line(s: &str) -> &str {
    s.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim()
}
