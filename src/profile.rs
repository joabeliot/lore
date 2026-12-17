// Project profiles (LOR-8 spec in skills/lore/SKILL.md; LOR-9 CLI; LOR-10 loader).
//
// - `create project --profile backend|frontend` scaffolds the shared core's
//   Tier-1 files with honest stubs, records the profile in config.yml and
//   gitignores lore/local/. Profile folders are listed in INDEX.md, not
//   created empty.
// - `lore migrate` moves a legacy lore (CONTEXT.md, architecture/{models,apis}.md)
//   to the profile layout without deleting anything; `--finish` removes the
//   originals once their copies are confirmed identical.
// - `lore context` prints Tier 1 for the project you're in — the session-start
//   hook's job. The old hook printed the last 150 lines of CONTEXT.md, which
//   cut the Focus/Phase/Open/Next header off as the log grew.

use crate::project::Project;
use crate::store::atomic_write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Profile {
    Backend,
    Frontend,
}

impl std::str::FromStr for Profile {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> anyhow::Result<Self> {
        match s.to_lowercase().as_str() {
            "backend" => Ok(Profile::Backend),
            "frontend" => Ok(Profile::Frontend),
            _ => anyhow::bail!("unknown profile '{}': use backend or frontend", s),
        }
    }
}

impl std::fmt::Display for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Profile::Backend => "backend",
            Profile::Frontend => "frontend",
        })
    }
}

/// Tier-2 rows INDEX.md lists for a profile: (path, load when). Created when
/// there's something true to put in them, not up front.
fn profile_rows(p: Profile) -> &'static [(&'static str, &'static str)] {
    match p {
        Profile::Backend => &[
            (
                "architecture/overview.md",
                "Structural changes: services, data flow, infra",
            ),
            (
                "architecture/services/<name>.md",
                "Working in that service (code-linked)",
            ),
            ("architecture/data/models.md", "Touching schemas or relationships"),
            ("architecture/data/migrations.md", "Writing or ordering a migration"),
            ("architecture/jobs.md", "Queues, scheduled tasks, workers"),
            ("architecture/security.md", "Auth, permissions, secrets (names only)"),
            ("apis/<surface>.md", "Changing an endpoint (code-linked)"),
            ("contracts/consumers/<client>.md", "Changing what a client depends on"),
            (
                "contracts/upstream/<service>.md",
                "Calling a third-party/internal service",
            ),
            (
                "ops/environments.md, ops/deploy.md, ops/runbooks/",
                "Deploying or operating it",
            ),
            ("ops/incidents/, ops/observability.md", "Debugging production"),
        ],
        Profile::Frontend => &[
            (
                "architecture/overview.md",
                "Structural changes: layers, state management, DI",
            ),
            (
                "architecture/modules/<area>.md",
                "Working in that code area (code-linked)",
            ),
            ("architecture/navigation.md", "Routes, gates, deep links"),
            ("architecture/state.md", "Where state lives, caching, persistence"),
            (
                "architecture/environments.md",
                "Hosts, env keys, build flavours (names only)",
            ),
            (
                "design/system.md, design/copy.md",
                "UI work: tokens, components, wording",
            ),
            (
                "contracts/<service>.md",
                "Calling a backend or third-party API (code-linked)",
            ),
            (
                "platform/ios.md, android.md, web.md",
                "Permissions, entitlements, store setup",
            ),
            ("analytics.md", "Adding or changing tracked events"),
            ("ops/release.md, ops/runbooks/", "Cutting a build or a release"),
        ],
    }
}

// ─── Scaffolding (create project --profile) ────────────────────────────────

/// Write the shared core's Tier-1 files for `profile`. Never overwrites a
/// file that's already there. Returns the files written.
pub fn scaffold(lore_dir: &Path, project: &str, profile: Profile) -> anyhow::Result<Vec<String>> {
    let today = chrono::Local::now().date_naive();
    let month = today.format("%Y-%m").to_string();
    let mut rows = String::new();
    for (path, when) in profile_rows(profile) {
        rows.push_str(&format!("| `{path}` (not written yet) | {when} |\n"));
    }
    let files: Vec<(String, String)> = vec![
        (
            "INDEX.md".into(),
            format!(
                "# lore Index — {project}\n\n**Profile:** {profile}\n\
                 **Always load (Tier 1):** `GUARDRAILS.md`, `STATE.md`, the latest entries in `log/` (`lore context` prints them).\n\n\
                 ## Tier 2 — Load When Relevant\n| File / Dir | Load when |\n|---|---|\n\
                 | `testing/registry.md` | Writing or reviewing tests |\n\
                 | `references.md` | Looking for docs that live outside lore/ |\n\
                 | `domain/glossary.md`, `domain/rules/<rule>.md` (not written yet) | Product terms; the behaviour a rule governs |\n\
                 | `features/<area>/<flow>.md` | Working on that flow (code-linked) |\n\
                 | `decisions/NNNN-<slug>.md` | Making or revisiting a significant decision |\n\
                 {rows}\n\
                 Profile files are created when there is something true to put in them, not before; drop the \
                 \"(not written yet)\" marker when you write one (`lore doctor` skips marked lines).\n\n\
                 ## Never Auto-Load\n`OG.md`, `MISSION.md` (human-only, if present) · `sessions/` (if present) · `local/` (this machine only, gitignored)\n\n\
                 ## Proposed Additions\n- [none yet]\n"
            ),
        ),
        (
            "GUARDRAILS.md".into(),
            format!(
                "# Guardrails — {project}\n\nRules true on every machine. Machine-specific facts (accounts, paths) go in `local/`.\n\n\
                 ## Always\n- [none yet]\n\n## Never\n- Edit `workspace/ticket.json` by hand; use `lore ticket`.\n\n## Conventions\n- [none yet]\n"
            ),
        ),
        (
            "STATE.md".into(),
            "# State\n\n**Focus:** [not set]\n**Phase:** [not set]\n**Open:** [none]\n**Next:** [not set]\n".into(),
        ),
        (
            format!("log/{month}.md"),
            format!("# Log — {month}\n\n### {today} — lore\nProject created with the {profile} profile.\n"),
        ),
        (
            "testing/registry.md".into(),
            "# Test Registry\n\n## Covered\n| Area | Test file | Type | Notes |\n|---|---|---|---|\n\n## Not Covered\n- Nothing recorded yet.\n".into(),
        ),
        (
            "references.md".into(),
            "# References\n\nDocs that live outside lore/. Link, don't copy.\n\n| Doc | What it is | Status |\n|---|---|---|\n".into(),
        ),
        (
            "local/README.md".into(),
            "This folder is gitignored: facts true only on this machine (accounts, absolute paths, devices, limits).\n".into(),
        ),
    ];
    let mut written = Vec::new();
    for (rel, content) in files {
        let path = lore_dir.join(&rel);
        if path.exists() {
            continue;
        }
        atomic_write(&path, content.as_bytes())?;
        written.push(rel);
    }
    Ok(written)
}

/// Add `lore/local/` to the project's .gitignore (created if missing), once.
pub fn gitignore_local(root: &Path) -> anyhow::Result<bool> {
    let path = root.join(".gitignore");
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if current
        .lines()
        .any(|l| matches!(l.trim(), "lore/local/" | "lore/local" | "/lore/local/" | "/lore/local"))
    {
        return Ok(false);
    }
    let mut next = current.clone();
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str("# lore: this machine's notes (accounts, paths) — never committed\nlore/local/\n");
    atomic_write(&path, next.as_bytes())?;
    Ok(true)
}

/// Record the profile in config.yml (an extra key older binaries ignore).
pub fn record_profile(config_file: &Path, profile: Profile) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(config_file)?;
    let mut v: serde_yaml::Value = serde_yaml::from_str(&text)?;
    if let serde_yaml::Value::Mapping(m) = &mut v {
        m.insert("profile".into(), profile.to_string().into());
    }
    atomic_write(config_file, serde_yaml::to_string(&v)?.as_bytes())
}

pub fn read_profile(config_file: &Path) -> Option<Profile> {
    let v: serde_yaml::Value = serde_yaml::from_str(&std::fs::read_to_string(config_file).ok()?).ok()?;
    v.get("profile")?.as_str()?.parse().ok()
}

// ─── CONTEXT.md parsing (shared by migrate and context) ─────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct LogEntry {
    /// YYYY-MM-DD
    pub date: String,
    /// The entry, from its `### ` line, unchanged except for trailing separators.
    pub text: String,
}

/// Split a CONTEXT.md (or a log file) into the header before the first dated
/// entry and the entries themselves.
pub fn split_context(text: &str) -> (String, Vec<LogEntry>) {
    let re = regex::Regex::new(r"^### (\d{4}-\d{2}-\d{2})").unwrap();
    let mut header = String::new();
    let mut entries: Vec<LogEntry> = Vec::new();
    for line in text.split_inclusive('\n') {
        if let Some(c) = re.captures(line) {
            entries.push(LogEntry {
                date: c[1].to_string(),
                text: String::new(),
            });
        }
        match entries.last_mut() {
            Some(e) => e.text.push_str(line),
            None => header.push_str(line),
        }
    }
    for e in &mut entries {
        e.text = trim_separators(&e.text);
    }
    (header, entries)
}

/// Drop trailing blank lines and `---` separators: layout, not content.
fn trim_separators(s: &str) -> String {
    let mut lines: Vec<&str> = s.lines().collect();
    while lines.last().is_some_and(|l| l.trim().is_empty() || l.trim() == "---") {
        lines.pop();
    }
    lines.join("\n") + "\n"
}

/// The state part of a CONTEXT.md header: from the first `**Focus:**`-style
/// line to the `## Log` heading (or the end of the header).
fn state_block(header: &str) -> String {
    let lines: Vec<&str> = header.lines().collect();
    let start = lines.iter().position(|l| l.starts_with("**")).unwrap_or(0);
    let end = lines
        .iter()
        .position(|l| l.trim_start().starts_with("## Log"))
        .unwrap_or(lines.len());
    let body = trim_separators(&lines[start.min(end)..end].join("\n"));
    if body.trim().is_empty() {
        header.trim().to_string() + "\n"
    } else {
        body
    }
}

// ─── lore migrate ──────────────────────────────────────────────────────────

pub fn cmd_migrate(profile: Option<&str>, finish: bool, confirm: Option<&str>, dry_run: bool) -> anyhow::Result<()> {
    let p = Project::resolve(None)?;
    let lore = PathBuf::from(&p.lore_dir);
    let config_file = PathBuf::from(&p.config_file);
    let profile: Profile = match profile {
        Some(s) => s.parse()?,
        None => read_profile(&config_file)
            .ok_or_else(|| anyhow::anyhow!("which profile? `lore migrate --profile backend|frontend`"))?,
    };
    if finish {
        return finish_migration(&p, &lore, profile, confirm);
    }

    let mut actions: Vec<String> = Vec::new();
    let mut by_hand: Vec<String> = Vec::new();
    let mut writes: Vec<(PathBuf, String)> = Vec::new();

    // 1. CONTEXT.md → STATE.md + log/YYYY-MM.md
    let context = lore.join("CONTEXT.md");
    if lore.join("STATE.md").exists() {
        actions.push("STATE.md already exists — CONTEXT.md split skipped".into());
    } else if let Ok(text) = std::fs::read_to_string(&context) {
        let (header, entries) = split_context(&text);
        writes.push((lore.join("STATE.md"), format!("# State\n\n{}", state_block(&header))));
        let mut months: std::collections::BTreeMap<String, Vec<&LogEntry>> = Default::default();
        for e in &entries {
            months.entry(e.date[..7].to_string()).or_default().push(e);
        }
        for (month, es) in &months {
            let path = lore.join(format!("log/{month}.md"));
            let mut body = std::fs::read_to_string(&path).unwrap_or_else(|_| format!("# Log — {month}\n"));
            for e in es {
                body.push('\n');
                body.push_str(&e.text);
            }
            writes.push((path, body));
        }
        actions.push(format!(
            "CONTEXT.md → STATE.md + {} entr{} in {} month file(s) under log/",
            entries.len(),
            if entries.len() == 1 { "y" } else { "ies" },
            months.len()
        ));
    }

    // 2. architecture files
    let models = lore.join("architecture/models.md");
    let apis = lore.join("architecture/apis.md");
    match profile {
        Profile::Backend => {
            for (from, to) in [
                (&models, lore.join("architecture/data/models.md")),
                (&apis, lore.join("apis/main.md")),
            ] {
                if let Ok(text) = std::fs::read_to_string(from) {
                    if to.exists() {
                        actions.push(format!(
                            "{} already exists — {} not copied",
                            rel(&lore, &to),
                            rel(&lore, from)
                        ));
                    } else {
                        writes.push((to.clone(), text));
                        actions.push(format!("{} → {}", rel(&lore, from), rel(&lore, &to)));
                    }
                }
            }
            if apis.exists() {
                by_hand.push("apis/main.md: split it per surface if it covers several; external services go to contracts/upstream/".into());
            }
        }
        Profile::Frontend => {
            for f in [&models, &apis] {
                if f.exists() {
                    by_hand.push(format!(
                        "{}: frontend content goes to architecture/modules/<area>.md, architecture/state.md or contracts/<service>.md — a judgment call, so it's left for you",
                        rel(&lore, f)
                    ));
                }
            }
        }
    }

    // 3–5. config, gitignore, local/
    by_hand.push("add front matter (paths, tests, verified_at) to code-linked files".into());
    by_hand.push("move machine-specific guardrails (accounts, local paths) to local/".into());
    by_hand.push("update INDEX.md to the new paths; add references.md for docs outside lore/".into());

    if dry_run {
        println!("Dry run — nothing written. `lore migrate --profile {profile}` would:");
    } else {
        for (path, content) in &writes {
            atomic_write(path, content.as_bytes())?;
        }
        record_profile(&config_file, profile)?;
        let ignored = gitignore_local(Path::new(&p.root))?;
        if ignored {
            actions.push("added lore/local/ to .gitignore".into());
        }
        std::fs::create_dir_all(lore.join("local"))?;
        crate::events::note_detail(format!("{profile}: {}", actions.join("; ")));
        println!("Migrated {} to the {} profile:", p.name, profile);
    }
    for a in &actions {
        println!("  ✓ {a}");
    }
    println!(
        "Nothing was deleted: the originals stay until `lore migrate --finish --confirm {}`.",
        p.name
    );
    println!("By hand:");
    for b in &by_hand {
        println!("  - {b}");
    }
    Ok(())
}

fn finish_migration(p: &Project, lore: &Path, profile: Profile, confirm: Option<&str>) -> anyhow::Result<()> {
    if confirm != Some(p.name.as_str()) {
        anyhow::bail!(
            "--finish removes CONTEXT.md and the migrated originals; confirm with --confirm {:?}. Nothing was changed.",
            p.name
        );
    }
    let mut removed = Vec::new();
    let mut kept = Vec::new();
    // CONTEXT.md: only when every entry is in log/ and STATE.md exists.
    let context = lore.join("CONTEXT.md");
    if let Ok(text) = std::fs::read_to_string(&context) {
        let (_, entries) = split_context(&text);
        let logged: String = std::fs::read_dir(lore.join("log"))
            .map(|d| {
                d.flatten()
                    .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let missing = entries.iter().filter(|e| !logged.contains(e.text.trim())).count();
        if lore.join("STATE.md").exists() && missing == 0 {
            std::fs::remove_file(&context)?;
            removed.push("CONTEXT.md".to_string());
        } else {
            kept.push(format!(
                "CONTEXT.md ({} entr{} not found in log/, or no STATE.md)",
                missing,
                if missing == 1 { "y" } else { "ies" }
            ));
        }
    }
    if profile == Profile::Backend {
        for (from, to) in [
            ("architecture/models.md", "architecture/data/models.md"),
            ("architecture/apis.md", "apis/main.md"),
        ] {
            let (f, t) = (lore.join(from), lore.join(to));
            if !f.exists() {
                continue;
            }
            if std::fs::read(&f).ok() == std::fs::read(&t).ok() {
                std::fs::remove_file(&f)?;
                removed.push(from.to_string());
            } else {
                kept.push(format!("{from} (differs from {to})"));
            }
        }
    }
    crate::events::note_detail(format!("finished: removed {}", removed.join(", ")));
    println!(
        "Removed: {}",
        if removed.is_empty() {
            "nothing".into()
        } else {
            removed.join(", ")
        }
    );
    for k in kept {
        println!("Kept: {k}");
    }
    Ok(())
}

fn rel(base: &Path, p: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).to_string_lossy().to_string()
}

// ─── lore context (the session-start loader) ───────────────────────────────

#[derive(Debug, Default, serde::Deserialize)]
struct FrontMatter {
    #[serde(default)]
    paths: Vec<String>,
}

fn front_matter(text: &str) -> Option<FrontMatter> {
    let rest = text.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    serde_yaml::from_str(&rest[..end]).ok()
}

/// Code-linked lore files whose `paths` match `target` (repo-relative).
pub fn files_for(lore: &Path, target: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![lore.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                if !matches!(name.as_str(), "workspace" | "sessions" | "local") {
                    stack.push(path);
                }
            } else if name.ends_with(".md") {
                if let Some(fm) = std::fs::read_to_string(&path).ok().as_deref().and_then(front_matter) {
                    if fm.paths.iter().any(|g| crate::gate::glob_to_regex(g).is_match(target)) {
                        out.push(path);
                    }
                }
            }
        }
    }
    out.sort();
    out
}

/// Tier 1 for the project at the cwd. Prints nothing (and succeeds) outside
/// one, so a global hook can call it anywhere.
pub fn cmd_context(entries: usize, for_path: Option<&str>, budget: Option<usize>) -> anyhow::Result<()> {
    print_context(&std::env::current_dir()?, entries, for_path, budget)
}

/// Claude Code adds at most 10,000 characters of a hook's stdout to the
/// model's context; past that it shows a 2,000-character preview and a file
/// path. The session-start hook prints within this, so Tier 1 always lands.
pub const HOOK_BUDGET: usize = 9_500;

fn rendered_len(sections: &[(String, String)]) -> usize {
    sections
        .iter()
        .map(|(t, b)| t.chars().count() + b.trim_end().chars().count() + 10)
        .sum()
}

fn cut_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    if let Some(i) = out.rfind('\n') {
        if i > max / 2 {
            out.truncate(i);
        }
    }
    out
}

/// Make `sections` fit `budget` characters, giving up the least important
/// text first: older log entries, long log entries, the list of other lore
/// projects, then the tail of the longest section. Says what it did.
pub fn fit_to_budget(mut sections: Vec<(String, String)>, head: &str, budget: usize) -> Vec<(String, String)> {
    let over = |s: &[(String, String)]| rendered_len(s) + head.chars().count() + 220 > budget;
    if !over(&sections) {
        return sections;
    }
    let mut cut: Vec<String> = Vec::new();
    if let Some(i) = sections.iter().position(|(t, _)| t.starts_with("latest ")) {
        let (_, mut entries) = split_context(&sections[i].1);
        let had = entries.len();
        let set = |sections: &mut Vec<(String, String)>, entries: &[LogEntry]| {
            sections[i] = (
                format!(
                    "latest {} log entr{}",
                    entries.len(),
                    if entries.len() == 1 { "y" } else { "ies" }
                ),
                entries
                    .iter()
                    .map(|e| e.text.trim_end())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            );
        };
        while entries.len() > 1 && over(&sections) {
            entries.remove(0);
            set(&mut sections, &entries);
        }
        if entries.len() < had {
            cut.push(format!("{} older log entries", had - entries.len()));
        }
        if over(&sections) {
            for e in &mut entries {
                if e.text.chars().count() > 700 {
                    e.text = format!("{}\n… (entry cut)", cut_chars(&e.text, 700));
                }
            }
            set(&mut sections, &entries);
            cut.push("long log entries".to_string());
        }
    }
    if over(&sections) {
        if let Some(i) = sections.iter().position(|(t, _)| t.starts_with("other lore projects")) {
            let n = sections[i].1.lines().count();
            sections[i].1 = format!("{n} of them; `lore context` lists them");
            cut.push("the list of other lore projects".to_string());
        }
    }
    // Last resort: the tail of whatever is longest, until it fits.
    for _ in 0..sections.len() * 2 {
        if !over(&sections) {
            break;
        }
        let excess = rendered_len(&sections) + head.chars().count() + 220 - budget;
        let Some(i) = (0..sections.len()).max_by_key(|i| sections[*i].1.chars().count()) else {
            break;
        };
        let len = sections[i].1.chars().count();
        let keep = len.saturating_sub(excess + 60).max(len / 3).max(200);
        if keep >= len {
            break;
        }
        sections[i].1 = format!(
            "{}\n… (cut here; read the file for the rest)",
            cut_chars(&sections[i].1, keep)
        );
        cut.push(format!("the end of {}", sections[i].0));
    }
    if !cut.is_empty() {
        sections.push((
            "trimmed".to_string(),
            format!(
                "To fit the 10,000 characters a session-start hook may add, this left out: {}. Run `lore context` for all of it.",
                cut.join("; ")
            ),
        ));
    }
    sections
}

/// Tier 1 for the project at or above `start`. A lore dir without a
/// config.yml (a service repo with only INDEX/GUARDRAILS/CONTEXT) counts.
pub fn print_context(
    start: &Path,
    entries: usize,
    for_path: Option<&str>,
    budget: Option<usize>,
) -> anyhow::Result<()> {
    let Some(lore) = crate::project::find_any_lore_dir(start) else {
        return Ok(());
    };
    let root = lore.parent().unwrap_or(Path::new(".")).to_path_buf();
    let sections: std::cell::RefCell<Vec<(String, String)>> = std::cell::RefCell::new(Vec::new());
    let show = |title: &str, body: &str| {
        sections
            .borrow_mut()
            .push((title.to_string(), body.trim_end().to_string()));
    };
    let read = |rel: &str| std::fs::read_to_string(lore.join(rel)).ok();
    let name = crate::project::project_name(&lore);

    let head = format!("=== lore: {} ({}) ===\n", name, lore.display());
    if let Some(s) = read("INDEX.md") {
        show("lore/INDEX.md", &s);
    }
    if let Some(s) = read("GUARDRAILS.md") {
        show("lore/GUARDRAILS.md", &s);
    }

    let mut log: Vec<LogEntry> = Vec::new();
    if let Some(s) = read("STATE.md") {
        show("lore/STATE.md", &s);
        let mut months: Vec<PathBuf> = std::fs::read_dir(lore.join("log"))
            .map(|d| {
                d.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "md"))
                    .collect()
            })
            .unwrap_or_default();
        months.sort();
        for m in months.iter().rev() {
            let (_, es) = split_context(&std::fs::read_to_string(m).unwrap_or_default());
            log.extend(es);
            if log.len() >= entries * 3 {
                break;
            }
        }
    } else if let Some(s) = read("CONTEXT.md") {
        // Legacy: the header block is the state — always all of it.
        let (header, es) = split_context(&s);
        show("lore/CONTEXT.md (header)", &header);
        log = es;
    }
    // Newest last, whichever order the file kept them in.
    log.sort_by(|a, b| a.date.cmp(&b.date));
    let latest = &log[log.len().saturating_sub(entries)..];
    if !latest.is_empty() {
        let body: Vec<&str> = latest.iter().map(|e| e.text.trim_end()).collect();
        show(
            &format!(
                "latest {} log entr{}",
                latest.len(),
                if latest.len() == 1 { "y" } else { "ies" }
            ),
            &body.join("\n\n"),
        );
    }

    if let Ok(rd) = std::fs::read_dir(lore.join("local")) {
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        for f in files {
            if f.file_name().is_some_and(|n| n == "README.md") {
                continue;
            }
            if let Ok(s) = std::fs::read_to_string(&f) {
                show(
                    &format!(
                        "lore/local/{} (this machine only)",
                        f.file_name().unwrap().to_string_lossy()
                    ),
                    &s,
                );
            }
        }
    }

    // A workspace lore (stablish/) with app lores below it (projects/x/lore):
    // say they exist, since only the nearest one is loaded (LOR-7, monorepos).
    let children = nested_lores(&root, 3);
    if !children.is_empty() {
        let lines: Vec<String> = children
            .iter()
            .map(|c| {
                let name = crate::models::read_config(&c.join("config.yml").to_string_lossy())
                    .map(|c| c.project)
                    .unwrap_or_default();
                format!(
                    "{}  ({})",
                    c.parent().unwrap_or(c).strip_prefix(&root).unwrap_or(c).display(),
                    name
                )
            })
            .collect();
        show(
            "other lore projects under here (run `lore context` inside one to load it)",
            &lines.join("\n"),
        );
    }

    // The detailed session log: point at it rather than print it.
    let sessions = crate::sessionlog::read_files(&lore, false);
    if let Some(f) = sessions
        .iter()
        .filter(|f| !f.entries.is_empty())
        .max_by_key(|f| f.entries.last().map(|e| e.ts.clone()))
    {
        show(
            "session log",
            &format!(
                "last logged: {} on {} at {} ({} entries, {})\n`lore takeover` shows where that session left off; `lore log show --last 30` the trail.",
                if f.meta.actor.is_empty() { "?" } else { &f.meta.actor },
                if f.meta.machine.is_empty() { "?" } else { &f.meta.machine },
                f.entries.last().map(|e| e.ts.as_str()).unwrap_or(""),
                f.entries.len(),
                f.rel
            ),
        );
    }

    // Keel and FML, when installed (link contract §3). Never fatal.
    let tools = crate::tools::tool_lines(&root);
    if !tools.is_empty() {
        show("Tools", &tools.join("\n"));
    }

    if let Some(target) = for_path {
        let abs = std::fs::canonicalize(target).unwrap_or_else(|_| PathBuf::from(target));
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        let rel = abs
            .strip_prefix(&root)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| target.to_string());
        for f in files_for(&lore, &rel) {
            if let Ok(s) = std::fs::read_to_string(&f) {
                show(
                    &format!(
                        "{} (covers {})",
                        f.strip_prefix(lore.parent().unwrap_or(&lore)).unwrap_or(&f).display(),
                        rel
                    ),
                    &s,
                );
            }
        }
    }
    let mut sections = sections.into_inner();
    if let Some(b) = budget {
        sections = fit_to_budget(sections, &head, b);
    }
    println!("{head}");
    for (title, body) in &sections {
        println!("--- {title} ---");
        println!("{}", body.trim_end());
        println!();
    }
    Ok(())
}

/// lore dirs (with a config.yml) below `root`, not counting root's own.
fn nested_lores(root: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, d)) = stack.pop() {
        if d > depth {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            if !path.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target" | "build" | "dist" | "Pods") {
                continue;
            }
            // A lore dir is one holding config.yml; a folder that merely
            // has the name (like the lore repo itself) is searched as usual.
            if name == "lore" && path.join("config.yml").exists() {
                if dir != root {
                    out.push(path);
                }
                continue;
            }
            stack.push((path, d + 1));
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONTEXT: &str = "# Context\n\n**Focus:** x\n**Phase:** R&D\n**Open:** a\n**Next:** b\n\n---\n\n## Log\n\n\
### 2026-10-09 — B\nsecond\n\n---\n\n### 2026-09-30 (cont.) — A\nfirst\nLoaded: x\n";

    #[test]
    fn context_splits_into_state_and_entries() {
        let (header, entries) = split_context(CONTEXT);
        assert_eq!(
            state_block(&header),
            "**Focus:** x\n**Phase:** R&D\n**Open:** a\n**Next:** b\n"
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].date, "2026-10-09");
        assert_eq!(entries[0].text, "### 2026-10-09 — B\nsecond\n");
        assert_eq!(entries[1].text, "### 2026-09-30 (cont.) — A\nfirst\nLoaded: x\n");
    }

    #[test]
    fn a_budget_drops_old_log_entries_first_and_says_so() {
        let entry = |d: u32| format!("### 2026-10-{d:02} — dev\n{}", "words ".repeat(120));
        let sections = vec![
            ("lore/GUARDRAILS.md".to_string(), "rules ".repeat(100)),
            (
                "latest 5 log entries".to_string(),
                (1..=5).map(entry).collect::<Vec<_>>().join("\n\n"),
            ),
            ("other lore projects under here".to_string(), "a\nb\nc".to_string()),
        ];
        let all = rendered_len(&sections);
        assert_eq!(
            fit_to_budget(sections.clone(), "head", all + 1000),
            sections,
            "under budget: untouched"
        );
        let fitted = fit_to_budget(sections.clone(), "head", 2500);
        assert!(rendered_len(&fitted) + 4 <= 2500, "{}", rendered_len(&fitted));
        assert_eq!(fitted[0], sections[0], "the rules are kept whole");
        assert!(fitted[1].0.starts_with("latest 2 log entr"), "{}", fitted[1].0);
        assert!(
            fitted[1].1.contains("2026-10-05") && !fitted[1].1.contains("2026-10-01"),
            "newest kept"
        );
        assert!(
            fitted.last().unwrap().1.contains("3 older log entries"),
            "{:?}",
            fitted.last()
        );
        // Even one enormous file is cut to fit rather than blowing the cap.
        let huge = vec![("lore/CONTEXT.md (header)".to_string(), "x".repeat(50_000))];
        let fitted = fit_to_budget(huge, "head", 9_500);
        assert!(rendered_len(&fitted) < 9_500);
        assert!(fitted[0].1.ends_with("(cut here; read the file for the rest)"));
    }

    #[test]
    fn front_matter_paths() {
        let fm = front_matter("---\npaths: [lib/a/**]\nverified_at: abc\n---\n# x\n").unwrap();
        assert_eq!(fm.paths, vec!["lib/a/**"]);
        assert!(front_matter("# no front matter\n").is_none());
    }
}
