// Shared hermetic harness for integration tests (ADR 0001 test plan, layer 2).
//
// Every Sandbox has its own temp HOME and repo dir, and runs the built binary
// against them — never the real ~/.lore.

#![allow(dead_code)] // each test file uses a different subset

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub struct Sandbox {
    pub root: PathBuf,
}

impl Sandbox {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!("lore-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("repo/lore/workspace")).unwrap();
        Sandbox { root }
    }

    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    pub fn repo(&self) -> PathBuf {
        self.root.join("repo")
    }

    pub fn lore_dir(&self) -> PathBuf {
        self.repo().join("lore")
    }

    pub fn ticket_json(&self) -> PathBuf {
        self.repo().join("lore/workspace/ticket.json")
    }

    /// A `lore` command with HOME and cwd pointed into the sandbox.
    pub fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_lore"));
        c.args(args).env("HOME", self.home()).current_dir(self.repo());
        // Hermetic: no real keel/fml, and nothing inherited from an agent
        // session that is itself running these tests under lore's hooks.
        c.env("LORE_NO_TOOLS", "1");
        for var in [
            "LORE_ACTOR",
            "LORE_SESSION",
            "LORE_AGENT",
            "LORE_LOG",
            "LORE_LOG_READS",
            "CLAUDE_ENV_FILE",
        ] {
            c.env_remove(var);
        }
        c.env("LORE_MACHINE", "testbox");
        c
    }

    /// Run lore from `cwd`, whatever the outcome.
    pub fn run_in(&self, cwd: &Path, args: &[&str]) -> Output {
        let mut c = self.cmd(args);
        c.current_dir(cwd);
        c.output().unwrap()
    }

    /// Run lore from the repo root, whatever the outcome.
    pub fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    /// Run lore and require it to succeed.
    pub fn lore(&self, args: &[&str]) -> Output {
        let out = self.run(args);
        assert!(out.status.success(), "lore {:?} failed:\n{}", args, text(&out));
        out
    }

    /// Run lore and require it to fail.
    pub fn lore_fails(&self, args: &[&str]) -> Output {
        let out = self.run(args);
        assert!(
            !out.status.success(),
            "lore {:?} should have failed:\n{}",
            args,
            text(&out)
        );
        out
    }

    /// `lore create project` in the repo with this shorthand; returns the session uid.
    pub fn create_project(&self, shorthand: &str) -> String {
        let repo = self.repo();
        let out = self.lore(&[
            "create",
            "project",
            "--name",
            "demo",
            "--description",
            "a demo",
            "--wrk-dir",
            repo.to_str().unwrap(),
            "--shorthand",
            shorthand,
        ]);
        stdout(&out)
            .lines()
            .find_map(|l| l.strip_prefix("Session UUID: "))
            .expect("create project prints the session uuid")
            .trim()
            .to_string()
    }

    pub fn tickets(&self) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(self.ticket_json()).unwrap()).unwrap()
    }

    pub fn ids(&self) -> Vec<String> {
        self.tickets()["tickets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    }

    pub fn ticket(&self, id: &str) -> serde_json::Value {
        self.tickets()["tickets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("no ticket {id}"))
    }

    pub fn status(&self, id: &str) -> String {
        self.ticket(id)["status"].as_str().unwrap().to_string()
    }

    pub fn write(&self, rel: &str, content: &str) {
        let p = self.repo().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.repo().join(rel)).unwrap()
    }

    /// Make the repo a git repo with one commit of everything in it.
    pub fn git_init(&self) {
        self.git(&["init", "-q", "-b", "main"]);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "init"]);
    }

    pub fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(self.repo())
            .env("HOME", self.home())
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {:?}: {}", args, text(&out));
        stdout(&out)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string()
}

pub fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// A ticket.json body with these ids, all `backlog`.
pub fn ticket_file(shorthand: &str, ids: &[&str], counter: u32) -> String {
    let tickets: Vec<String> = ids
        .iter()
        .map(|id| {
            format!(
                r#"{{"id":"{id}","name":"t","description":"","context":[],"plan":null,"status":"backlog","priority":"P2","tags":[],"source":"test","created":"2026-10-17","assigned_to":null,"started_at":null,"completed_at":null,"logs":[]}}"#
            )
        })
        .collect();
    format!(
        r#"{{"shorthand":"{shorthand}","tickets":[{}],"counter":{counter}}}"#,
        tickets.join(",")
    )
}

impl Sandbox {
    /// A repo with a `lore/` folder nobody registered: no config.yml, no
    /// `~/.lore` project — what a service repo looks like.
    pub fn unregistered() -> Self {
        let sb = Sandbox::new();
        sb.write("lore/INDEX.md", "# lore Index\n");
        sb.write("lore/GUARDRAILS.md", "# Guardrails\n- be careful\n");
        sb.write(
            "lore/CONTEXT.md",
            "# Context\n\n**Focus:** shipping\n**Next:** wire the hooks\n",
        );
        sb
    }

    /// `git init` with this `user.name`.
    pub fn git_as(&self, user: &str) {
        self.git_init();
        self.git(&["config", "user.name", user]);
        self.git(&["config", "user.email", "dev@example.com"]);
    }

    /// Run `lore <args>` with `input` on stdin.
    pub fn run_stdin(&self, args: &[&str], input: &str, envs: &[(&str, &str)]) -> Output {
        use std::io::Write;
        let mut c = self.cmd(args);
        for (k, v) in envs {
            c.env(k, v);
        }
        let mut child = c
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    /// `lore hook <event>` with this payload; `cwd` and `session_id` filled in.
    pub fn hook(&self, event: &str, session: &str, mut payload: serde_json::Value) -> Output {
        payload["session_id"] = session.into();
        if payload.get("cwd").is_none() {
            payload["cwd"] = self.repo().to_string_lossy().to_string().into();
        }
        self.run_stdin(&["hook", event], &payload.to_string(), &[])
    }

    /// Every session-log file under lore/log/sessions, sorted.
    pub fn session_logs(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let root = self.lore_dir().join("log/sessions");
        if let Ok(days) = std::fs::read_dir(&root) {
            for day in days.flatten() {
                if let Ok(files) = std::fs::read_dir(day.path()) {
                    out.extend(files.flatten().map(|f| f.path()));
                }
            }
        }
        out.sort();
        out
    }

    pub fn log_json(&self, args: &[&str]) -> Vec<serde_json::Value> {
        let mut a = vec!["log", "show", "--json"];
        a.extend_from_slice(args);
        serde_json::from_str(&stdout(&self.lore(&a))).unwrap()
    }
}
