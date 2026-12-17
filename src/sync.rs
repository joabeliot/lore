// `lore sync` — get lore off this machine.
//
// A session log only helps a takeover if it has left the machine that wrote
// it. `lore sync` commits what changed under `lore/` (and nothing else) and,
// with `--push`, pushes the current branch to its upstream. It never forces,
// never touches other paths, and skips a repo that is mid-merge or mid-rebase.
//
// The hooks can run it for you: with `LORE_AUTOSYNC=commit` (or `push`) in the
// environment, `lore hook stop` and `lore hook session-end` start a detached
// `lore sync` after logging, so each finished turn is committed (and pushed).
// It is off by default: commits and pushes on someone's branch are theirs to
// opt into.

use crate::project::find_any_lore_dir;
use std::path::Path;
use std::process::{Command, Stdio};

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("git failed")
            .trim()
            .to_string())
    }
}

/// What a sync did.
#[derive(Debug, PartialEq)]
pub enum Synced {
    /// Nothing under lore/ had changed (and nothing needed pushing).
    Clean,
    Committed {
        files: usize,
        commit: String,
        pushed: Option<String>,
    },
    /// Nothing new to commit, but earlier commits were pushed.
    Pushed(String),
}

pub fn sync(lore: &Path, push: bool, message: Option<&str>) -> anyhow::Result<Synced> {
    let root = lore.parent().unwrap_or(lore);
    let rel = lore
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "lore".into());
    let fail = |e: String| anyhow::anyhow!(e);
    let git_dir =
        git(root, &["rev-parse", "--absolute-git-dir"]).map_err(|_| anyhow::anyhow!("not a git repository"))?;
    for marker in [
        "MERGE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "CHERRY_PICK_HEAD",
        "BISECT_LOG",
    ] {
        if Path::new(&git_dir).join(marker).exists() {
            anyhow::bail!(
                "the repo is in the middle of a merge, rebase, cherry-pick or bisect; not committing into it"
            );
        }
    }
    let dirty = git(root, &["status", "--porcelain", "--", &rel]).map_err(fail)?;
    let files = dirty.lines().filter(|l| !l.trim().is_empty()).count();
    let mut commit = None;
    if files > 0 {
        git(root, &["add", "--", &rel]).map_err(fail)?;
        let actor = crate::actor::resolve_in(root);
        let msg = message
            .map(str::to_string)
            .unwrap_or_else(|| format!("lore: session log and state ({actor}) [skip ci]"));
        // `-- <path>` commits only lore/, whatever else is staged.
        git(root, &["commit", "-q", "-m", &msg, "--", &rel]).map_err(fail)?;
        commit = Some(git(root, &["rev-parse", "--short", "HEAD"]).map_err(fail)?);
    }
    let mut pushed = None;
    if push {
        let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).map_err(fail)?;
        if branch == "HEAD" {
            anyhow::bail!("detached HEAD: committed, but there is no branch to push");
        }
        let upstream = git(root, &["rev-parse", "--abbrev-ref", "@{upstream}"]).map_err(|_| {
            anyhow::anyhow!("branch {branch} has no upstream; push it once with `git push -u origin {branch}`")
        })?;
        let ahead: usize = git(root, &["rev-list", "--count", "@{upstream}..HEAD"])
            .map_err(fail)?
            .parse()
            .unwrap_or(0);
        if ahead > 0 {
            git(root, &["push", "-q"]).map_err(|e| anyhow::anyhow!("push to {upstream} failed: {e}"))?;
            pushed = Some(upstream);
        }
    }
    Ok(match (commit, pushed) {
        (Some(commit), pushed) => Synced::Committed { files, commit, pushed },
        (None, Some(up)) => Synced::Pushed(up),
        (None, None) => Synced::Clean,
    })
}

/// `lore sync [--push] [--message M] [--quiet]`.
pub fn cmd_sync(push: bool, message: Option<&str>, quiet: bool) -> anyhow::Result<()> {
    let Some(lore) = find_any_lore_dir(&std::env::current_dir()?) else {
        if !quiet {
            eprintln!("lore: no lore/ here or above");
        }
        return Ok(());
    };
    let done = sync(&lore, push, message)?;
    crate::events::note_detail(format!("{done:?}"));
    if quiet {
        return Ok(());
    }
    match done {
        Synced::Clean => println!(
            "lore/ is committed{}; nothing to do",
            if push { " and pushed" } else { "" }
        ),
        Synced::Committed { files, commit, pushed } => println!(
            "Committed {files} lore file(s) as {commit}{}",
            match pushed {
                Some(up) => format!(" and pushed to {up}"),
                None if push => String::new(),
                None => " (not pushed: add --push)".to_string(),
            }
        ),
        Synced::Pushed(up) => println!("Pushed to {up}"),
    }
    Ok(())
}

/// Start `lore sync` detached, for the hooks: the hook returns at once and
/// the commit (and push) happen behind it. Failures are silent by design.
pub fn spawn_detached(root: &Path, push: bool) {
    use std::os::unix::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = Command::new(exe);
    cmd.arg("sync").arg("--quiet");
    if push {
        cmd.arg("--push");
    }
    let _ = cmd
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
}
