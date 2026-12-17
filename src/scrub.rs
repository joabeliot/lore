// Secret scrubbing for everything the session log writes.
//
// The log keeps what people and agents said verbatim, and it is committed and
// pushed. So every string goes through `scrub` first: anything that looks
// like a key, token or password becomes `<redacted>`. The rules err towards
// redacting too much — a lost word in a log is cheap, a pushed key is not.
//
// What is caught:
//   - private key blocks (PEM, OpenSSH, PGP), even cut off mid-block
//   - provider key shapes (Anthropic, OpenAI, Stripe, GitHub, GitLab, AWS,
//     Google, Slack, npm, Hugging Face, SendGrid, Shopify, Plaid, Telegram, …)
//   - JWTs
//   - `scheme://user:password@host`
//   - `Authorization:` headers and `Bearer …` tokens
//   - `--password x`, `--token=x`, `curl -u user:pass`
//   - `NAME=value` / `"name": "value"` / `name: value` where the name looks
//     secret (password, secret, token, api key, credential, *_KEY, …)
//   - "the password is hunter2" (a value with a digit or symbol in it)
//   - long high-entropy strings shortly after password|secret|token|key
//
// What is deliberately kept: `$VARS` and `<placeholders>` (references, not
// values), plain numbers (`max_tokens=4096`), function calls and prose.

use regex::{Captures, Regex};
use std::sync::OnceLock;

pub const REDACTED: &str = "<redacted>";

struct Rules {
    private_key: Regex,
    provider: Regex,
    jwt: Regex,
    url_creds: Regex,
    authorization: Regex,
    bearer: Regex,
    flag: Regex,
    curl_user: Regex,
    assign: Regex,
    spoken: Regex,
    near_keyword: Regex,
}

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        let re = |s: &str| Regex::new(s).expect("scrub rule compiles");
        Rules {
            private_key: re(
                r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----|\z)",
            ),
            provider: re(concat!(
                r"\b(?:",
                r"sk-ant-[A-Za-z0-9_-]{16,}",
                r"|sk-(?:proj-|svcacct-|admin-|or-v1-)?[A-Za-z0-9_-]{20,}",
                r"|[sr]k_(?:live|test)_[A-Za-z0-9]{10,}",
                r"|whsec_[A-Za-z0-9+/=]{16,}",
                r"|gh[pousr]_[A-Za-z0-9]{20,}",
                r"|github_pat_[A-Za-z0-9_]{20,}",
                r"|glpat-[A-Za-z0-9_-]{16,}",
                r"|(?:AKIA|ASIA)[0-9A-Z]{16}",
                r"|AIza[0-9A-Za-z_-]{30,}",
                r"|ya29\.[A-Za-z0-9_-]{20,}",
                r"|xox[abeoprs]-[A-Za-z0-9-]{10,}",
                r"|xapp-[A-Za-z0-9-]{10,}",
                r"|npm_[A-Za-z0-9]{30,}",
                r"|hf_[A-Za-z0-9]{30,}",
                r"|SG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}",
                r"|shp(?:at|ss|ca|pa)_[a-fA-F0-9]{20,}",
                r"|(?:access|public|link)-(?:sandbox|development|production)-[0-9a-f]{8}-[0-9a-f-]{20,}",
                r"|[0-9]{8,10}:AA[A-Za-z0-9_-]{30,}",
                r"|dop_v1_[a-f0-9]{40,}",
                r"|sbp_[a-f0-9]{30,}",
                r"|AGE-SECRET-KEY-1[A-Z0-9]{20,}",
                r")",
            )),
            jwt: re(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?:\.[A-Za-z0-9_-]*)?"),
            url_creds: re(r"([A-Za-z][A-Za-z0-9+.-]*://[^\s:/@]+):([^\s@/]+)@"),
            authorization: re(r#"(?i)(authorization["']?\s*[:=]\s*["']?(?:[A-Za-z]+\s+)?)([^\s"']+)"#),
            bearer: re(r"(?i)\b(bearer|basic)(\s+)([A-Za-z0-9._~+/=-]{8,})"),
            flag: re(concat!(
                r#"(?i)(--?(?:password|passwd|pass|token|secret|api[-_]?key|auth[-_]?token|access[-_]?token"#,
                r#"|client[-_]?secret|private[-_]?key|secret[-_]?key)(?:=|\s+))("[^"]*"|'[^']*'|\S+)"#,
            )),
            curl_user: re(r"((?:^|\s)(?:-u|--user)\s+[^\s:]+:)(\S+)"),
            assign: re(concat!(
                r#"(?i)(["']?)([A-Za-z0-9_.-]*(?:password|passwd|pwd|secret|token|api[_-]?key|access[_-]?key"#,
                r#"|private[_-]?key|credential|passphrase|signature|cookie|dsn|key)[A-Za-z0-9_.-]*)(["']?)"#,
                r#"(\s*[=:]\s*)("(?:[^"\\]|\\.)*"|'[^']*'|[^\s,;&)}\]"']+)"#,
            )),
            spoken: re(r#"(?i)\b((?:password|passwd|passphrase|secret|token|api key|pin)\s+(?:is|was|are)\s*:?\s+)["'`]?([^\s,;"'`]+)["'`]?"#),
            near_keyword: re(
                r"(?i)((?:password|passwd|secret|token|key|credential)[^\n]{0,40}?)\b([A-Za-z0-9+_=-]{20,})",
            ),
        }
    })
}

/// `text` with everything secret-looking replaced by `<redacted>`.
pub fn scrub(text: &str) -> String {
    let r = rules();
    let mut s = r.private_key.replace_all(text, REDACTED).into_owned();
    s = r
        .url_creds
        .replace_all(&s, |c: &Captures| format!("{}:{}@", &c[1], REDACTED))
        .into_owned();
    s = r.provider.replace_all(&s, REDACTED).into_owned();
    s = r.jwt.replace_all(&s, REDACTED).into_owned();
    s = r
        .authorization
        .replace_all(&s, |c: &Captures| {
            if is_reference(&c[2]) {
                c[0].to_string()
            } else {
                format!("{}{}", &c[1], REDACTED)
            }
        })
        .into_owned();
    s = r
        .bearer
        .replace_all(&s, |c: &Captures| {
            let v = &c[3];
            if v.chars().any(|ch| ch.is_ascii_digit()) || v.len() >= 24 {
                format!("{}{}{}", &c[1], &c[2], REDACTED)
            } else {
                c[0].to_string()
            }
        })
        .into_owned();
    s = r
        .flag
        .replace_all(&s, |c: &Captures| {
            if is_reference(unquote(&c[2])) {
                c[0].to_string()
            } else {
                format!("{}{}", &c[1], REDACTED)
            }
        })
        .into_owned();
    s = r
        .curl_user
        .replace_all(&s, |c: &Captures| {
            if is_reference(&c[2]) {
                c[0].to_string()
            } else {
                format!("{}{}", &c[1], REDACTED)
            }
        })
        .into_owned();
    s = r.assign.replace_all(&s, assign_rule).into_owned();
    s = r
        .spoken
        .replace_all(&s, |c: &Captures| {
            let v = &c[2];
            let has_digit = v.chars().any(|ch| ch.is_ascii_digit());
            let has_symbol = v
                .chars()
                .any(|ch| !ch.is_ascii_alphanumeric() && ch != '-' && ch != '.');
            if !is_reference(v) && ((v.len() >= 6 && (has_digit || has_symbol)) || v.len() >= 16) {
                format!("{}{}", &c[1], REDACTED)
            } else {
                c[0].to_string()
            }
        })
        .into_owned();
    // One keyword can be followed by several values; each pass takes one.
    for _ in 0..4 {
        let next = r
            .near_keyword
            .replace_all(&s, |c: &Captures| {
                if high_entropy(&c[2]) {
                    format!("{}{}", &c[1], REDACTED)
                } else {
                    c[0].to_string()
                }
            })
            .into_owned();
        if next == s {
            break;
        }
        s = next;
    }
    s
}

fn unquote(v: &str) -> &str {
    let b = v.as_bytes();
    if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] {
        &v[1..v.len() - 1]
    } else {
        v
    }
}

/// A reference to a value rather than a value: `$VAR`, `${VAR}`, `<name>`,
/// `{{ x }}`, `%VAR%`, or nothing at all.
fn is_reference(v: &str) -> bool {
    let v = v.trim();
    v.is_empty()
        || v == REDACTED
        || v.starts_with('$')
        || v.starts_with('<')
        || v.starts_with("{{")
        || v.starts_with('%')
        || v.starts_with("***")
        || matches!(
            v.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "none" | "nil" | "undefined" | "yes" | "no" | "redacted" | "xxx" | "..." | "…"
        )
}

fn assign_rule(c: &Captures) -> String {
    let (name, sep, raw) = (&c[2], &c[4], &c[5]);
    let keep = || c[0].to_string();
    let redact = || format!("{}{}{}{}{}", &c[1], name, &c[3], sep, REDACTED);
    let quoted = unquote(raw).len() != raw.len();
    let v = unquote(raw);
    if is_reference(v) {
        return keep();
    }
    let lower = name.to_ascii_lowercase();
    let passwordish = ["pass", "pwd", "pin", "secret", "key"]
        .iter()
        .any(|w| lower.contains(w));
    // Counts and sizes: `max_tokens=4096`, `tokens: 146949`.
    if v.chars().all(|ch| ch.is_ascii_digit() || ch == '.') && !passwordish {
        return keep();
    }
    // Code, not a value: `token = get_token()`, `key = env["X"]`.
    if !quoted && (v.contains('(') || v.contains('[')) {
        return keep();
    }
    // A bare `key` names too many things (sort key, map key); it needs proof.
    let strong = lower != "key"
        && (lower != "keys")
        && (!lower.ends_with("key")
            || lower.ends_with("_key")
            || lower.ends_with("-key")
            || lower.ends_with(".key")
            || lower.ends_with("apikey")
            || lower.len() > 3 && name.ends_with("KEY"));
    let strong = strong
        || [
            "password",
            "passwd",
            "pwd",
            "secret",
            "token",
            "credential",
            "passphrase",
        ]
        .iter()
        .any(|w| lower.contains(w));
    let tight = sep == "=";
    if strong && tight {
        return redact();
    }
    if strong && quoted && v.len() >= 4 {
        return redact();
    }
    let has_digit = v.chars().any(|ch| ch.is_ascii_digit());
    let has_symbol = v
        .chars()
        .any(|ch| !ch.is_ascii_alphanumeric() && ch != '_' && ch != '-' && ch != '.' && ch != '/');
    if strong && ((v.len() >= 6 && (has_digit || has_symbol)) || v.len() >= 16) && !looks_like_path(v) {
        return redact();
    }
    if high_entropy(v) {
        return redact();
    }
    keep()
}

fn looks_like_path(v: &str) -> bool {
    v.contains('/') && (v.starts_with('/') || v.starts_with("./") || v.starts_with("~/") || v.contains('.'))
}

/// Long and random-looking: lower + upper + digit together, or letters with
/// at least a fifth digits (hex, base32). Identifiers and prose are neither.
fn high_entropy(v: &str) -> bool {
    if v.len() < 20 {
        return false;
    }
    let lower = v.chars().any(|c| c.is_ascii_lowercase());
    let upper = v.chars().any(|c| c.is_ascii_uppercase());
    let digits = v.chars().filter(|c| c.is_ascii_digit()).count();
    let alpha = lower || upper;
    (lower && upper && digits > 0) || (alpha && digits * 5 >= v.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every one of these must come out without the secret part.
    ///
    /// The fixtures are split with `concat!` on purpose: written whole, they
    /// look like real keys to GitHub's push protection and block the push.
    #[test]
    fn secrets_are_redacted() {
        let cases: &[(&str, &str)] = &[
            // provider shapes
            (
                concat!("my key is sk-", "ant-api03-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789 ok"),
                "AbCdEfGhIjKl",
            ),
            (
                concat!("OPENAI sk-", "proj-abcdefghijklmnopqrstuvwxyz012345"),
                "abcdefghijklmnop",
            ),
            (concat!("sk", "-abcdefghijklmnopqrstuvwxyz012345"), "abcdefghijkl"),
            (concat!("stripe sk_", "live_51HxYzAbCdEfGhIjKlMn"), "51HxYzAbCd"),
            (concat!("rk_", "test_51HxYzAbCdEfGhIjKlMn"), "51HxYzAbCd"),
            (concat!("whs", "ec_abcdefghijklmnopqrstuvwx"), "abcdefghijkl"),
            (
                concat!("gh", "p_abcdefghijklmnopqrstuvwxyz0123456789"),
                "abcdefghijklmnop",
            ),
            (
                concat!("gh", "o_abcdefghijklmnopqrstuvwxyz0123456789"),
                "abcdefghijklmnop",
            ),
            (
                concat!("github_", "pat_11ABCDEFG0abcdefghijkl_mnopqrstuvwxyz"),
                "11ABCDEFG0",
            ),
            (concat!("gl", "pat-abcdefghijklmnopqrst"), "abcdefghijkl"),
            (concat!("aws AK", "IAIOSFODNN7EXAMPLE here"), "IOSFODNN7"),
            (concat!("AI", "zaSyA-abcdefghijklmnopqrstuvwxyz01234"), "SyA-abcdef"),
            (concat!("xo", "xb-123456789012-abcdefghijkl"), "123456789012"),
            (concat!("np", "m_abcdefghijklmnopqrstuvwxyz0123456789"), "abcdefghijkl"),
            (concat!("h", "f_abcdefghijklmnopqrstuvwxyzABCDEFGH"), "abcdefghijkl"),
            (
                concat!("S", "G.abcdefghijklmnopqrstuv.abcdefghijklmnopqrstuvwxyz"),
                "abcdefghijkl",
            ),
            (
                concat!("access-", "sandbox-12345678-abcd-1234-abcd-1234567890ab"),
                "12345678-abcd",
            ),
            (
                concat!("bot 123456789:", "AAabcdefghijklmnopqrstuvwxyz0123456"),
                "AAabcdefgh",
            ),
            // JWT
            (
                concat!(
                    "jwt ey",
                    "JhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.ey",
                    "JzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
                ),
                "JhbGciOiJI",
            ),
            // urls
            ("postgres://admin:hunter2pass@db.internal:5432/app", "hunter2pass"),
            ("https://joab:s3cr3t@example.com/x", "s3cr3t"),
            // headers
            ("curl -H 'Authorization: Bearer abc123def456ghi789'", "abc123def456"),
            ("Authorization: Basic dXNlcjpwYXNzd29yZA==", "dXNlcjpwYXNz"),
            ("\"authorization\": \"token abcdefgh\"", "abcdefgh"),
            ("use bearer 9f8e7d6c5b4a for that", "9f8e7d6c5b4a"),
            // flags
            ("mysql --password hunter2 -h db", "hunter2"),
            ("tool --token=abc123 --verbose", "abc123"),
            ("x --api-key 'k1 with space'", "k1 with space"),
            ("curl -u joab:hunter2 https://x", "hunter2"),
            // assignments, env style
            ("STRIPE_SECRET_KEY=whatever-it-is", "whatever-it-is"),
            ("export DB_PASSWORD=hunter2", "hunter2"),
            ("PGPASSWORD=pw psql -h x", "=pw"),
            ("KEEL_TOKEN=abc", "=abc"),
            ("API_KEY=\"quoted value\"", "quoted value"),
            ("apikey=abcd", "abcd"),
            ("JWT_SECRET='s p a c e'", "s p a c e"),
            ("ENCRYPTION_KEY=0123", "0123"),
            ("url?token=abcdef&x=1", "abcdef"),
            // assignments, config style
            ("\"password\": \"hunter2\"", "hunter2"),
            ("'client_secret': 'abcd'", "abcd"),
            ("password: hunter2", "hunter2"),
            ("secret: p@ssw0rd!", "p@ssw0rd"),
            ("token = \"abcd1234\"", "abcd1234"),
            ("api_key: abcdefghijklmnopqrst", "abcdefghijkl"),
            ("the password is: Tr0ub4dor&3", "Tr0ub4dor"),
            // high entropy near a keyword
            ("the key is 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b", "9f86d081884c"),
            ("token for staging -> AbCdEf0123456789GhIjKl ok", "AbCdEf0123456789"),
            ("secret (rotate soon) Zx9Kq2Lm8Np4Rs6Tv0Wy", "Zx9Kq2Lm8N"),
            ("key: 9f86d081884c7d659a2feaa0c55ad015", "9f86d081884c"),
        ];
        for (input, secret) in cases {
            let out = scrub(input);
            assert!(!out.contains(secret), "leaked {secret:?}: {input} -> {out}");
            assert!(out.contains(REDACTED), "nothing redacted: {input} -> {out}");
        }
    }

    #[test]
    fn private_key_blocks_go_whole_even_when_cut_off() {
        let pem = "before\n-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA7\nabc/def+ghi=\n-----END RSA PRIVATE KEY-----\nafter";
        assert_eq!(scrub(pem), "before\n<redacted>\nafter");
        let ssh = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n";
        assert_eq!(scrub(ssh), "<redacted>");
        let pgp = "x -----BEGIN PGP PRIVATE KEY BLOCK-----\nlQOYBF\n-----END PGP PRIVATE KEY BLOCK----- y";
        assert_eq!(scrub(pgp), "x <redacted> y");
    }

    #[test]
    fn the_name_and_shape_survive_so_the_log_still_reads() {
        assert_eq!(scrub("export DB_PASSWORD=hunter2"), "export DB_PASSWORD=<redacted>");
        assert_eq!(scrub("\"password\": \"hunter2\","), "\"password\": <redacted>,");
        assert_eq!(
            scrub("postgres://admin:pw@db:5432/app"),
            "postgres://admin:<redacted>@db:5432/app"
        );
        assert_eq!(
            scrub("curl -H 'Authorization: Bearer abc123def456'"),
            "curl -H 'Authorization: Bearer <redacted>'"
        );
        assert_eq!(scrub("a=1 TOKEN=x b=2"), "a=1 TOKEN=<redacted> b=2");
        assert_eq!(
            scrub("keel set preprod/api STRIPE_KEY (v3)"),
            "keel set preprod/api STRIPE_KEY (v3)"
        );
    }

    /// Ordinary text and commands must come through untouched.
    #[test]
    fn ordinary_text_is_left_alone() {
        for s in [
            "fix the login bug and run the tests",
            "edit src/token_store.rs (+12 -3)",
            "$ cargo test --test events",
            "$ git commit -m \"LOR-3: gate fields\"",
            "commit 0e47885 on feat/0.2.0: lore: STATE + log",
            "max_tokens=4096 and tokens: 146949",
            "let token = get_token();",
            "let api_key = std::env::var(\"API_KEY\")?;",
            "author: joab",
            "the key idea is to keep one file per session",
            "sort key=name",
            "primary key: id",
            "TOKEN=$KEEL_TOKEN keel run",
            "API_KEY=${API_KEY} and SECRET=<your secret>",
            "--password $DB_PASSWORD",
            "Authorization: Bearer $TOKEN",
            "password: required",
            "the password is required for staging",
            "the token is stored in keel, not here",
            "secret: the thing we talked about",
            "basic authentication is fine here",
            "session 00893aaf-19fa-41d2-8238-13269b9b3ca0 started",
            "https://github.com/joabeliot/lore.git",
            "see lore/decisions/conductor-and-gates.md for the token gate",
            "tokens in progress: LOR-3, LOR-4",
            "ssh-keygen -t ed25519 -C joab",
            "keyboard shortcuts and monkey patches",
            "",
        ] {
            assert_eq!(scrub(s), s);
        }
    }

    #[test]
    fn scrubbing_twice_changes_nothing() {
        let once = scrub("DB_PASSWORD=hunter2 and sk-ant-api03-AbCdEfGhIjKlMnOpQrStUvWxYz and password: hunter2");
        assert_eq!(scrub(&once), once);
    }

    #[test]
    fn many_secrets_in_one_text() {
        let out =
            scrub("A_TOKEN=one B_SECRET=two\nC_PASSWORD=three\nkeys: AbCdEf0123456789GhIjKl and Zx9Kq2Lm8Np4Rs6Tv0Wy1");
        for leaked in ["one", "two", "three", "AbCdEf", "Zx9Kq2"] {
            assert!(!out.contains(leaked), "{out}");
        }
    }
}
