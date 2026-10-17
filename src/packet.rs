// `lore packet` — a work packet for a builder agent, from a ticket and the
// contracts (feature docs) that list it (LOR-12; playbook: ideas/agentic-dev.md §3).
//
// The parts that made packets work on Flock:
//   - a common context block: repo root, file tools only inside the repo, no
//     shell, edit first, real identifiers only;
//   - an exact path manifest — headless agents can't list directories — of
//     files to open and files allowed to change, and "do not touch other files";
//   - what must not change (protected files);
//   - the named tests that decide "done";
//   - evidence from the last failed attempt or review, not vibes.
// The conductor's builder brief is this packet.

use crate::contracts;
use crate::gate;
use crate::models::{load_ticket_file, Ticket};
use crate::project::Project;
use std::path::Path;

#[derive(Debug, Default, Clone)]
pub struct PacketOptions {
    /// Extra globs the builder may change (besides the contracts' `paths`).
    pub allow: Vec<String>,
    /// Extra files to open first.
    pub read: Vec<String>,
    /// Let the builder run shell commands (default: no — headless builders abort on a denied command).
    pub shell: bool,
    /// Lines the conductor adds (attempt number, commit rules).
    pub extra_rules: Vec<String>,
}

/// Files under `root` matching any glob, sorted.
fn expand(files: &[String], globs: &[String]) -> Vec<String> {
    let res: Vec<regex::Regex> = globs.iter().map(|g| gate::glob_to_regex(g)).collect();
    let mut out: Vec<String> = files
        .iter()
        .filter(|f| res.iter().any(|r| r.is_match(f)))
        .cloned()
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn build(p: &Project, t: &Ticket, o: &PacketOptions) -> String {
    let linked: Vec<contracts::Contract> = contracts::load(&p.lore_dir)
        .into_iter()
        .filter(|c| c.tickets.contains(&t.id))
        .collect();
    let files = gate::project_files(&p.root);
    let mut allow_globs: Vec<String> = linked.iter().flat_map(|c| c.paths.clone()).collect();
    allow_globs.extend(o.allow.iter().cloned());
    let mut test_globs: Vec<String> = linked.iter().flat_map(|c| c.tests.clone()).collect();
    test_globs.sort();
    test_globs.dedup();
    let may_change = expand(&files, &allow_globs);
    let mut to_open: Vec<String> = may_change.clone();
    to_open.extend(o.read.iter().cloned());
    to_open.sort();
    to_open.dedup();
    let protected = gate::protected_files(&p.root, &t.protect);

    let mut b = format!("# Work packet: {} — {}\n\n", t.id, t.name);
    b.push_str("## Rules\n");
    b.push_str(&format!(
        "- Repository root: `{}`. Use only file read/edit tools, and only inside it.\n",
        p.root
    ));
    if o.shell {
        b.push_str("- You may run shell commands inside the repository root.\n");
    } else {
        b.push_str("- Never run shell commands. Read and edit files; lore runs the checks.\n");
    }
    b.push_str("- Edit first, then reply with a 3-line summary of what you changed.\n");
    b.push_str("- Use only identifiers that exist: open a file before editing it.\n");
    if may_change.is_empty() && allow_globs.is_empty() {
        b.push_str("- Change only what the task needs; say which files you changed.\n");
    } else {
        b.push_str("- **Do not touch any file not listed under \"Files you may change\".**\n");
    }
    for r in &o.extra_rules {
        b.push_str(&format!("- {r}\n"));
    }

    b.push_str(&format!(
        "\n## Task\n{}\n",
        if t.description.trim().is_empty() {
            &t.name
        } else {
            t.description.trim()
        }
    ));

    if !to_open.is_empty() {
        b.push_str("\n## Open these first\n");
        for f in &to_open {
            b.push_str(&format!("- `{f}`\n"));
        }
    }
    if !allow_globs.is_empty() {
        b.push_str("\n## Files you may change\n");
        for f in &may_change {
            b.push_str(&format!("- `{f}`\n"));
        }
        let new_files: Vec<&String> = allow_globs.iter().filter(|g| g.contains('*')).collect();
        if !new_files.is_empty() {
            b.push_str(&format!(
                "- new files only under: {}\n",
                new_files
                    .iter()
                    .map(|g| format!("`{g}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    if !t.protect.is_empty() {
        b.push_str("\n## Must not change\n");
        for f in &protected {
            b.push_str(&format!("- `{f}`\n"));
        }
        b.push_str(&format!(
            "(protected: {} — a changed hash fails the gate)\n",
            t.protect.join(", ")
        ));
    }

    let named: Vec<String> = t
        .verify
        .iter()
        .map(|v| {
            format!(
                "- {}: `{}`{}",
                v.name,
                v.cmd,
                v.cwd.as_deref().map(|c| format!(" (in `{c}`)")).unwrap_or_default()
            )
        })
        .collect();
    let tests = expand(&files, &test_globs);
    if !named.is_empty() || !tests.is_empty() || linked.iter().any(|c| !c.checks.is_empty()) {
        b.push_str("\n## Done means\n");
        for n in named {
            b.push_str(&format!("{n}\n"));
        }
        for c in &linked {
            for ch in &c.checks {
                b.push_str(&format!("- {} (contract `{}`)\n", ch, c.doc));
            }
        }
        if !tests.is_empty() {
            b.push_str(&format!(
                "- these tests keep passing: {}\n",
                tests.iter().map(|t| format!("`{t}`")).collect::<Vec<_>>().join(", ")
            ));
        }
    }

    // Evidence from the last failure or review.
    let last_fail = t
        .logs
        .iter()
        .rev()
        .find(|l| matches!(l.event.as_str(), "attempt_failed" | "reviewed"));
    if let Some(l) = last_fail
        .filter(|l| l.event == "attempt_failed" || l.detail.as_deref().is_some_and(|d| d.starts_with("changes")))
    {
        b.push_str(&format!(
            "\n## The last attempt failed — evidence\n{}\n",
            l.detail.as_deref().unwrap_or("")
        ));
    }

    if !linked.is_empty() || !t.context.is_empty() {
        b.push_str("\n## Contract and context (from lore)\n");
        let mut docs: Vec<String> = linked.iter().map(|c| c.doc.clone()).collect();
        docs.extend(t.context.iter().cloned());
        docs.dedup();
        for d in docs {
            if let Ok(s) = std::fs::read_to_string(Path::new(&p.lore_dir).join(&d)) {
                b.push_str(&format!("\n### lore/{d}\n{}\n", s.trim()));
            }
        }
    }
    b
}

pub fn cmd_packet(session: Option<&str>, id: &str, o: &PacketOptions, out: Option<&str>) -> anyhow::Result<()> {
    let p = Project::resolve(session)?;
    let t = load_ticket_file(&p.ticket_path, &p.shorthand)?
        .tickets
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| anyhow::anyhow!("Ticket '{}' not found in session {}", id, p.uid))?;
    let packet = build(&p, &t, o);
    match out {
        Some(path) => {
            crate::store::atomic_write(path, packet.as_bytes())?;
            println!("Wrote the packet for {} to {}", id, path);
        }
        None => print!("{packet}"),
    }
    Ok(())
}
