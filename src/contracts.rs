// Contract linking (LOR-11).
//
// A feature doc is the contract. Its front matter says what proves it and
// what's building it:
//
//   ---
//   paths: [lib/catalog/**]
//   tests: [test/catalog/**]
//   flows: [tests/fml/catalog.fml]          # F*ML flows that exercise it
//   tickets: [FLK-12, FLK-13]               # the work implementing it
//   checks: ["catalog flow: fml run tests/fml/catalog.fml"]
//   verified_at: 3f2a1c9
//   ---
//
// `lore contracts` prints contract → flows → tests → tickets → status.
// `lore inspect` runs a contract's `checks` for every ticket the contract
// lists (and fails when a listed flow is missing), so the done gate covers
// "the contract still holds", not just the ticket's own verify steps.

use crate::gate::{self, CheckRecord};
use crate::models::load_ticket_file;
use crate::project::Project;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, Deserialize, PartialEq)]
pub struct Contract {
    #[serde(skip)]
    pub doc: String,
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub tests: Vec<String>,
    #[serde(default)]
    pub flows: Vec<String>,
    #[serde(default)]
    pub tickets: Vec<String>,
    /// "name: command", like a ticket's verify steps.
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub verified_at: Option<String>,
}

fn parse(text: &str) -> Option<Contract> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    serde_yaml::from_str(&rest[..end]).ok()
}

/// Every feature doc with front matter, as a contract (doc path relative to lore/).
pub fn load(lore_dir: &str) -> Vec<Contract> {
    let base = Path::new(lore_dir).join("features");
    let mut out = Vec::new();
    let mut stack = vec![base];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path: PathBuf = e.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "md") {
                if let Some(mut c) = std::fs::read_to_string(&path).ok().as_deref().and_then(parse) {
                    c.doc = path
                        .strip_prefix(lore_dir)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .to_string();
                    out.push(c);
                }
            }
        }
    }
    out.sort_by(|a, b| a.doc.cmp(&b.doc));
    out
}

/// The checks inspect adds for `ticket`: each linked contract's flows must
/// exist, and its checks must pass.
pub fn linked_checks(p: &Project, ticket: &str, run: &dyn Fn(&str, &str, &str) -> CheckRecord) -> Vec<CheckRecord> {
    let mut out = Vec::new();
    for c in load(&p.lore_dir)
        .into_iter()
        .filter(|c| c.tickets.iter().any(|t| t == ticket))
    {
        for f in &c.flows {
            let exists = Path::new(&p.root).join(f).exists();
            out.push(CheckRecord {
                name: format!("{}: flow {}", c.doc, f),
                kind: "linked".into(),
                ok: exists,
                code: None,
                timed_out: false,
                duration_ms: 0,
                tail: if exists {
                    String::new()
                } else {
                    format!("{f} is listed in {} but doesn't exist", c.doc)
                },
            });
        }
        for spec in &c.checks {
            let (name, cmd) = spec
                .split_once(':')
                .map(|(n, c)| (n.trim(), c.trim()))
                .unwrap_or(("check", spec.as_str()));
            out.push(run(&format!("{}: {}", c.doc, name), cmd, &p.root));
        }
    }
    out
}

pub fn cmd_contracts(json: bool) -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    let contracts = load(&p.lore_dir);
    let tf = load_ticket_file(&p.ticket_path, &p.shorthand)?;
    let status_of = |id: &str| {
        tf.tickets
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.status.to_string())
            .unwrap_or_else(|| "missing".into())
    };
    let files = gate::project_files(&p.root);
    let count = |globs: &[String]| -> usize {
        let res: Vec<regex::Regex> = globs.iter().map(|g| gate::glob_to_regex(g)).collect();
        files.iter().filter(|f| res.iter().any(|r| r.is_match(f))).count()
    };

    if json {
        let v: Vec<serde_json::Value> = contracts
            .iter()
            .map(|c| {
                serde_json::json!({
                    "doc": c.doc,
                    "paths": c.paths,
                    "flows": c.flows.iter().map(|f| serde_json::json!({"path": f, "exists": Path::new(&p.root).join(f).exists()})).collect::<Vec<_>>(),
                    "tests": c.tests,
                    "test_files": count(&c.tests),
                    "tickets": c.tickets.iter().map(|t| serde_json::json!({"id": t, "status": status_of(t)})).collect::<Vec<_>>(),
                    "checks": c.checks,
                    "verified_at": c.verified_at,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    if contracts.is_empty() {
        println!("No contracts: no file under lore/features/ has front matter (paths/tests/flows/tickets/checks).");
        return Ok(());
    }
    for c in &contracts {
        println!(
            "📜 {}{}",
            c.doc,
            c.verified_at
                .as_deref()
                .map(|v| format!("  (verified at {v})"))
                .unwrap_or_default()
        );
        if !c.flows.is_empty() {
            let flows: Vec<String> = c
                .flows
                .iter()
                .map(|f| {
                    format!(
                        "{}{}",
                        f,
                        if Path::new(&p.root).join(f).exists() {
                            ""
                        } else {
                            " ❌ missing"
                        }
                    )
                })
                .collect();
            println!("   flows:   {}", flows.join(", "));
        }
        if !c.tests.is_empty() {
            println!("   tests:   {} ({} file(s))", c.tests.join(", "), count(&c.tests));
        }
        if !c.tickets.is_empty() {
            let t: Vec<String> = c
                .tickets
                .iter()
                .map(|id| format!("{} [{}]", id, status_of(id)))
                .collect();
            println!("   tickets: {}", t.join(", "));
        }
        if !c.checks.is_empty() {
            println!("   checks:  {}", c.checks.join("; "));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_becomes_a_contract() {
        let c = parse(
            "---\npaths: [lib/a/**]\nflows: [f.fml]\ntickets: [X-1]\nchecks: [\"flow: fml run f.fml\"]\n---\n# A\n",
        )
        .unwrap();
        assert_eq!(c.flows, vec!["f.fml"]);
        assert_eq!(c.tickets, vec!["X-1"]);
        assert_eq!(c.checks, vec!["flow: fml run f.fml"]);
        assert!(parse("# no front matter").is_none());
    }
}
