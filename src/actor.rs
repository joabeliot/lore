// Who did it (link contract §1, shared with Keel and FML).
//
// One string names the actor everywhere:
//   a person  → their git username, e.g. `joabeliot`: `LORE_USER`, else `git config lore.user`,
//               else the active `gh` login, else `git config user.name`
//   an agent  → `<git username> <Agent> (<Model>)`, e.g. `joabeliot Claude (Fable)`
//
// Resolution order, identical in all three tools:
//   1. env `LORE_ACTOR` when set and non-empty (session hooks export it for agents)
//   2. `git config user.name` in the cwd
//   3. `$USER`
//
// The model is named by its short family (`claude-fable-5-2` → `Fable`), so
// the actor string stays stable across point releases.

use std::path::Path;

/// Model families we name. Order matters when an id holds two (`gpt-5-codex`).
const FAMILIES: &[(&str, &str)] = &[
    ("fable", "Fable"),
    ("mythos", "Mythos"),
    ("opus", "Opus"),
    ("sonnet", "Sonnet"),
    ("haiku", "Haiku"),
    ("codex", "Codex"),
    ("gemini", "Gemini"),
    ("gpt", "GPT"),
    ("grok", "Grok"),
    ("llama", "Llama"),
    ("mistral", "Mistral"),
    ("deepseek", "DeepSeek"),
    ("qwen", "Qwen"),
    ("kimi", "Kimi"),
];

/// Words in a model id that never name the family.
const NOISE: &[&str] = &[
    "claude",
    "anthropic",
    "openai",
    "google",
    "models",
    "model",
    "latest",
    "preview",
    "us",
    "eu",
    "apac",
    "global",
    "v1",
    "v2",
];

/// `claude-fable-5-2` → `Fable`, `us.anthropic.claude-3-5-sonnet-20241022-v2:0`
/// → `Sonnet`, `Opus 5.5` → `Opus`. An id with no known family keeps its
/// first meaningful word, capitalised; an empty id gives an empty name.
pub fn short_model(id: &str) -> String {
    let id = id.trim();
    // `claude-fable-5-2[1m]` → drop the context-window suffix.
    let id = id.split('[').next().unwrap_or(id).trim();
    if id.is_empty() {
        return String::new();
    }
    let lower = id.to_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for (word, name) in FAMILIES {
        if tokens
            .iter()
            .any(|t| t == word || (t.starts_with(word) && t[word.len()..].chars().all(|c| c.is_ascii_digit())))
        {
            return (*name).to_string();
        }
    }
    let first = tokens
        .iter()
        .find(|t| !NOISE.contains(t) && t.chars().any(|c| c.is_ascii_alphabetic()) && t.len() > 1);
    match first {
        Some(t) => {
            let mut c = t.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        }
        None => id.to_string(),
    }
}

/// One line, no control characters, no ` · ` (the log header's separator).
pub fn clean(s: &str) -> String {
    let one: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .replace('·', "-");
    one.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The person's git username at `dir`. A display name (`Joab Eliot`) is not a
/// username, so the handle wins when one is known:
///   1. env `LORE_USER`
///   2. `git config lore.user`
///   3. the active GitHub login of the `gh` CLI (read from its hosts file, no network)
///   4. `git config user.name`
pub fn git_user(dir: &Path) -> Option<String> {
    if let Some(u) = std::env::var("LORE_USER")
        .ok()
        .map(|u| clean(&u))
        .filter(|u| !u.is_empty())
    {
        return Some(u);
    }
    git_config(dir, "lore.user")
        .or_else(gh_login)
        .or_else(|| git_config(dir, "user.name"))
}

fn git_config(dir: &Path, key: &str) -> Option<String> {
    let out = std::process::Command::new("git")
        .args(["config", key])
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let name = clean(&String::from_utf8_lossy(&out.stdout));
    (!name.is_empty()).then_some(name)
}

/// The account `gh` is switched to for github.com: the `user:` line of the
/// `github.com:` block in `$GH_CONFIG_DIR/hosts.yml` (default `~/.config/gh`).
/// Only that one line is read; the tokens in the same file are never touched.
fn gh_login() -> Option<String> {
    let dir = std::env::var_os("GH_CONFIG_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config").join("gh")))?;
    gh_login_from(&std::fs::read_to_string(dir.join("hosts.yml")).ok()?)
}

fn gh_login_from(hosts: &str) -> Option<String> {
    let mut in_github = false;
    for line in hosts.lines() {
        if !line.starts_with(' ') && !line.starts_with('\t') {
            in_github = line.trim_end() == "github.com:";
            continue;
        }
        // The host's own `user:` sits one level in (4 spaces); deeper ones are the `users:` map.
        if in_github && line.starts_with("    user:") {
            let u = clean(line["    user:".len()..].trim().trim_matches(|c| c == '"' || c == '\''));
            return (!u.is_empty()).then_some(u);
        }
    }
    None
}

#[cfg(test)]
mod gh_tests {
    use super::gh_login_from;

    #[test]
    fn reads_only_the_active_github_login() {
        let hosts = "github.com:\n    git_protocol: https\n    users:\n        other:\n            oauth_token: x\n        joabeliot:\n    user: joabeliot\n    oauth_token: y\nghe.example.com:\n    user: someoneelse\n";
        assert_eq!(gh_login_from(hosts).as_deref(), Some("joabeliot"));
        assert_eq!(gh_login_from("ghe.example.com:\n    user: a\n"), None);
        assert_eq!(gh_login_from(""), None);
    }
}

/// The person at this checkout: git username, else `$USER`. Never `LORE_ACTOR`
/// — inside an agent session that names the agent, and this is who the agent
/// works for (the author of the prompts).
pub fn user_in(dir: &Path) -> String {
    git_user(dir)
        .or_else(|| std::env::var("USER").ok().map(|u| clean(&u)).filter(|u| !u.is_empty()))
        .unwrap_or_else(|| "unknown".to_string())
}

/// The actor for the cwd (contract §1).
pub fn resolve() -> String {
    resolve_in(&std::env::current_dir().unwrap_or_else(|_| ".".into()))
}

pub fn resolve_in(dir: &Path) -> String {
    match std::env::var("LORE_ACTOR")
        .ok()
        .map(|a| clean(&a))
        .filter(|a| !a.is_empty())
    {
        Some(a) => a,
        None => user_in(dir),
    }
}

/// `<user> <Agent> (<Model>)`; without a model, `<user> <Agent>`.
pub fn compose(user: &str, agent: &str, model: &str) -> String {
    let agent = clean(agent);
    let model = short_model(model);
    let mut s = clean(user);
    if !agent.is_empty() {
        s.push(' ');
        s.push_str(&agent);
    }
    if !model.is_empty() {
        s.push_str(&format!(" ({model})"));
    }
    s
}

/// A value safe inside single quotes in sh.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// `lore actor [--agent A] [--model M] [--set-env]`.
pub fn cmd_actor(agent: Option<&str>, model: Option<&str>, set_env: bool) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    let actor = match (agent, model) {
        (None, None) => resolve_in(&cwd),
        (a, m) => compose(&user_in(&cwd), a.unwrap_or("Claude"), m.unwrap_or("")),
    };
    if set_env {
        println!("export LORE_ACTOR={}", sh_quote(&actor));
    } else {
        println!("{actor}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_ids_become_family_names() {
        for (id, want) in [
            ("claude-fable-5-2", "Fable"),
            ("claude-opus-5-5", "Opus"),
            ("claude-sonnet-5-5", "Sonnet"),
            ("claude-haiku-5-5", "Haiku"),
            ("claude-mythos-5-2", "Mythos"),
            ("claude-3-5-sonnet-20241022", "Sonnet"),
            ("claude-opus-4-1-20250805", "Opus"),
            ("claude-fable-5-2[1m]", "Fable"),
            ("us.anthropic.claude-3-5-sonnet-20241022-v2:0", "Sonnet"),
            ("anthropic/claude-opus-5", "Opus"),
            ("Fable", "Fable"),
            ("Fable 5.2", "Fable"),
            ("opus", "Opus"),
            ("gpt-5-codex", "Codex"),
            ("gpt-5", "GPT"),
            ("gpt5", "GPT"),
            ("gemini-2.5-pro", "Gemini"),
            ("models/gemini-3-pro-preview", "Gemini"),
            ("o3-mini", "O3"),
            ("some-new-thing-9", "Some"),
            ("", ""),
            ("   ", ""),
        ] {
            assert_eq!(short_model(id), want, "{id}");
        }
    }

    #[test]
    fn an_agent_is_user_agent_model() {
        assert_eq!(
            compose("joabeliot", "Claude", "claude-fable-5-2"),
            "joabeliot Claude (Fable)"
        );
        assert_eq!(compose("joabeliot", "Claude", ""), "joabeliot Claude");
        assert_eq!(compose("jo\nab", "Codex", "gpt-5-codex"), "jo ab Codex (Codex)");
    }

    #[test]
    fn actors_are_one_clean_line() {
        assert_eq!(clean("  a \n b\t· c "), "a b - c");
    }

    #[test]
    fn quoting_survives_a_quote() {
        assert_eq!(sh_quote("o'brien Claude (Fable)"), r"'o'\''brien Claude (Fable)'");
    }
}
