#!/bin/bash
# lore — Project Memory System Installer
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/joabeliot/lore/main/install.sh | bash
#   ./install.sh                    # Install CLI + Claude Code hooks (if Claude detected)
#   ./install.sh --skill-dir <path> # Install a skill
#   ./install.sh --claude           # (Re-)install Claude Code hooks and skill
#   ./install.sh --verify           # Verify the Claude Code hooks are correctly installed
#
# Flags:
#   --skill-dir <path>    Install a specific skill (e.g., ~/.hermes/skills/lore)
#   --skill <name>        Skill to install: lore (default), larn, limn, all
#   --hooks <path>        Install git hooks into a project
#   --merge-union <path>  Add `merge=union` for lore's log files to a project's .gitattributes
#   --claude              Wire lore into Claude Code: the session-log hooks (SessionStart,
#                         UserPromptSubmit, PostToolUse, PostToolUseFailure, Stop, SessionEnd)
#                         and the skill. Idempotent; other hooks are kept; settings.json is
#                         backed up before any change; an older lore SessionStart hook is swapped.
#   --verify              Check that the Claude Code hooks are present and correct (no writes)
#   --help                Show this help
#
# Examples:
#   curl -fsSL https://raw.githubusercontent.com/joabeliot/lore/main/install.sh | bash
#   ./install.sh --skill-dir ~/.hermes/skills/lore --skill all
#   ./install.sh --claude
#   ./install.sh --verify

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
HOOKS_DIR="$SCRIPT_DIR/hooks"
BIN_DIR="${HOME}/.local/bin"
SKILL_DIR=""
SKILL_NAME="lore"
PROJECT_DIR=""
UNION_DIR=""
INSTALL_CLAUDE=false
VERIFY_CLAUDE=false
DID_SOMETHING=false

usage() {
  sed -n '3,26p' "$0" | sed 's/^# \{0,1\}//'
  exit 0
}

install_cli() {
  mkdir -p "$BIN_DIR"
  local binary=""

  # Check for pre-built binary in releases
  local arch=""
  local os=""
  case "$(uname -m)" in
    x86_64) arch="x64" ;;
    aarch64|arm64) arch="arm64" ;;
    *) echo "[lore] Unknown architecture: $(uname -m). Building from source..." ;;
  esac
  case "$(uname -s)" in
    Darwin) os="macos" ;;
    Linux) os="linux" ;;
    *) echo "[lore] Unknown OS: $(uname -s). Building from source..." ;;
  esac

  if [ -n "$arch" ] && [ -n "$os" ]; then
    local release_url="https://github.com/joabeliot/lore/releases/latest/download/lore-${os}-${arch}.tar.gz"
    echo "[lore] Downloading pre-built binary..."
    if curl -fsSL "$release_url" -o /tmp/lore-release.tar.gz 2>/dev/null; then
      tar -xzf /tmp/lore-release.tar.gz -C /tmp/ 2>/dev/null
      if [ -f /tmp/lore ]; then
        cp /tmp/lore "$BIN_DIR/lore"
        chmod +x "$BIN_DIR/lore"
        rm -f /tmp/lore /tmp/lore-release.tar.gz
        echo "[lore] CLI installed → $BIN_DIR/lore"
        return
      fi
      rm -f /tmp/lore-release.tar.gz
    fi
    echo "[lore] Pre-built binary not available. Building from source..."
  fi

  # Build from source (only works when running from a local clone)
  if [ -f "$SCRIPT_DIR/Cargo.toml" ] && command -v cargo &>/dev/null; then
    echo "[lore] Building from source (cargo)..."
    (cd "$SCRIPT_DIR" && cargo build --release) || {
      echo "[lore] Error: cargo build failed."
      exit 1
    }
    cp "$SCRIPT_DIR/target/release/lore" "$BIN_DIR/lore"
    chmod +x "$BIN_DIR/lore"
    echo "[lore] CLI installed → $BIN_DIR/lore"
    return
  fi

  # No pre-built binary and no local source — give clear instructions
  echo "[lore] No pre-built binary available for your platform yet."
  echo "[lore] To install from source:"
  echo "[lore]   git clone https://github.com/joabeliot/lore.git"
  echo "[lore]   cd lore"
  echo "[lore]   cargo build --release"
  echo "[lore]   cp target/release/lore ~/.local/bin/lore"
  exit 1
}

install_shell_function() {
  local marker="# __lore_takeme__"
  local snippet
  snippet="
$marker
lore() {
  if [[ \"\$1\" == \"takeme\" && -n \"\$2\" ]]; then
    local dir
    dir=\$(command lore \"\$@\")
    local code=\$?
    [[ \$code -eq 0 && -n \"\$dir\" ]] && cd \"\$dir\" || return \$code
  else
    command lore \"\$@\"
  fi
}"

  local installed=false
  for rc in "$HOME/.zshrc" "$HOME/.bashrc"; do
    [ -f "$rc" ] || continue
    if ! grep -qF "$marker" "$rc"; then
      printf '\n%s\n' "$snippet" >> "$rc"
      echo "[lore] Shell function added → $rc"
      installed=true
    else
      echo "[lore] Shell function already present in $rc (skipped)"
      installed=true
    fi
  done

  if [ "$installed" = false ]; then
    echo "[lore] No .zshrc or .bashrc found. Add this to your shell config manually:"
    printf '%s\n' "$snippet"
  fi
}

install_skill() {
  local skill_name="$1"
  local target_dir="$SKILL_DIR"

  case "$skill_name" in
    lore|larn|limn) ;;
    all)
      install_skill lore
      install_skill larn
      install_skill limn
      return
      ;;
    *)
      echo "[lore] Unknown skill: $skill_name. Valid: lore, larn, limn, all"
      exit 1
      ;;
  esac

  local skill_source="$SCRIPT_DIR/skills/$skill_name/SKILL.md"
  if [ ! -f "$skill_source" ]; then
    echo "[lore] Error: skill file not found: $skill_source"
    exit 1
  fi

  mkdir -p "$target_dir"
  cp "$skill_source" "$target_dir/SKILL.md"
  echo "[lore] Skill '$skill_name' installed → $target_dir/SKILL.md"

  # Copy scripts directory if it exists
  if [ -d "$SCRIPT_DIR/skills/$skill_name/scripts" ]; then
    local scripts_target="$target_dir/scripts"
    mkdir -p "$scripts_target"
    cp -r "$SCRIPT_DIR/skills/$skill_name/scripts/"* "$scripts_target/" 2>/dev/null || true
    echo "[lore] Skill scripts installed → $scripts_target/"
  fi
}

verify_claude() {
  local settings="$HOME/.claude/settings.json"

  if [ ! -f "$settings" ]; then
    echo "[lore] ✗ $settings not found"
    echo "[lore]   Fix: run  ./install.sh --claude"
    return 1
  fi

  if ! command -v python3 &>/dev/null; then
    echo "[lore] ✗ python3 not found — cannot verify"
    return 1
  fi

  python3 - <<'PYEOF'
import json, os, shutil, subprocess, sys

settings_path = os.path.expanduser("~/.claude/settings.json")
EVENTS = [
    ("SessionStart", "session-start"),
    ("UserPromptSubmit", "user-prompt"),
    ("PostToolUse", "post-tool"),
    ("PostToolUseFailure", "post-tool-failure"),
    ("Stop", "stop"),
    ("SessionEnd", "session-end"),
]

try:
    with open(settings_path) as f:
        settings = json.load(f)
except Exception as e:
    print(f"[lore] ✗ Could not parse settings.json: {e}")
    sys.exit(1)

hooks = settings.get("hooks", {}) if isinstance(settings, dict) else {}
ok = True

def commands(event):
    out = []
    for entry in hooks.get(event, []) or []:
        for h in (entry.get("hooks") or []) if isinstance(entry, dict) else []:
            out.append(h.get("command", "") if isinstance(h, dict) else "")
    return out

for event, name in EVENTS:
    cmds = commands(event)
    if any(f"lore hook {name}" in c for c in cmds):
        print(f"[lore] ✓ {event:<19} → lore hook {name}")
    else:
        ok = False
        print(f"[lore] ✗ {event:<19} has no `lore hook {name}`")

old = [c for c in commands("SessionStart")
       if "lore hook session-start" not in c
       and ("lore context" in c or "lore/CONTEXT.md" in c or "lore/GUARDRAILS.md" in c)]
if old:
    ok = False
    print("[lore] ✗ an older lore SessionStart hook is still installed (it would load the context twice)")

lore_bin = shutil.which("lore") or os.path.expanduser("~/.local/bin/lore")
if os.path.isfile(lore_bin) and os.access(lore_bin, os.X_OK):
    try:
        probe = subprocess.run([lore_bin, "hook", "--help"], capture_output=True, timeout=10)
        version = subprocess.run([lore_bin, "--version"], capture_output=True, text=True, timeout=10).stdout.strip()
        if probe.returncode == 0:
            print(f"[lore] ✓ {lore_bin} ({version}) has `lore hook`")
        else:
            ok = False
            print(f"[lore] ✗ {lore_bin} ({version}) is too old: no `lore hook` — reinstall the CLI (./install.sh)")
    except Exception as e:
        ok = False
        print(f"[lore] ✗ could not run {lore_bin}: {e}")
else:
    ok = False
    print("[lore] ✗ the lore CLI is not installed (not on PATH, not in ~/.local/bin)")

skill_path = os.path.expanduser("~/.claude/skills/lore/SKILL.md")
if os.path.exists(skill_path):
    print(f"[lore] ✓ Skill installed at {skill_path}")
else:
    ok = False
    print(f"[lore] ✗ Skill not found at {skill_path}")

if not ok:
    print("[lore]   Fix: run  ./install.sh --claude")
    sys.exit(1)
PYEOF
}

install_hooks() {
  local git_hooks_dir="$PROJECT_DIR/.git/hooks"
  if [ ! -d "$PROJECT_DIR/.git" ]; then
    echo "[lore] Error: $PROJECT_DIR is not a git repository."
    exit 1
  fi
  cp "$HOOKS_DIR/post-commit.sh" "$git_hooks_dir/post-commit"
  chmod +x "$git_hooks_dir/post-commit"
  echo "[lore] Hook installed → $git_hooks_dir/post-commit"
}

install_claude() {
  local settings="$HOME/.claude/settings.json"
  local claude_dir="$HOME/.claude"

  if [ ! -d "$claude_dir" ]; then
    echo "[lore] Claude Code not detected ($claude_dir not found) — skipping."
    return
  fi

  if ! command -v python3 &>/dev/null; then
    echo "[lore] Warning: python3 not found — cannot write Claude hooks. Add manually, one per event:"
    echo '  SessionStart → lore hook session-start      UserPromptSubmit → lore hook user-prompt'
    echo '  PostToolUse → lore hook post-tool           PostToolUseFailure → lore hook post-tool-failure'
    echo '  Stop → lore hook stop                       SessionEnd → lore hook session-end'
    return
  fi

  python3 - <<'PYEOF' || return 1
import json, os, shutil, sys, tempfile, time

settings_path = os.path.expanduser("~/.claude/settings.json")

# One `lore hook <event>` per Claude Code event. The hooks write the session
# log (who said what, what the agent did) into the project's lore/, and
# session-start also prints `lore context` (Tier 1) for the model. They do
# nothing outside a repo with a lore/ folder and always exit 0.
# ~/.local/bin is put on PATH because a GUI-launched Claude may not have it.
def command(name):
    return f'PATH="$HOME/.local/bin:$PATH" lore hook {name} 2>/dev/null || true'

# (event, hook name, timeout in seconds)
EVENTS = [
    ("SessionStart", "session-start", 30),
    ("UserPromptSubmit", "user-prompt", 10),
    ("PostToolUse", "post-tool", 10),
    ("PostToolUseFailure", "post-tool-failure", 10),
    ("Stop", "stop", 10),
    ("SessionEnd", "session-end", 10),
]

def is_old_lore_hook(cmd):
    """An earlier lore SessionStart hook: the stock `tail -150 CONTEXT.md`
    template, a customised copy of it, or the 0.1 `lore context` hook."""
    return "lore hook session-start" not in cmd and (
        "lore context" in cmd or "lore/CONTEXT.md" in cmd or "lore/GUARDRAILS.md" in cmd
    )

if os.path.exists(settings_path):
    try:
        with open(settings_path) as f:
            settings = json.load(f)
    except Exception as e:
        print(f"[lore] ✗ {settings_path} is not valid JSON ({e}); not touching it. Fix it and re-run.")
        sys.exit(1)
    if not isinstance(settings, dict):
        print(f"[lore] ✗ {settings_path} is not a JSON object; not touching it.")
        sys.exit(1)
else:
    settings = {}

before = json.dumps(settings, sort_keys=True)
hooks = settings.setdefault("hooks", {})
if not isinstance(hooks, dict):
    print(f"[lore] ✗ \"hooks\" in {settings_path} is not an object; not touching it.")
    sys.exit(1)

notes = []
for event, name, timeout in EVENTS:
    entries = hooks.setdefault(event, [])
    if not isinstance(entries, list):
        print(f"[lore] ✗ hooks.{event} is not a list; not touching it.")
        sys.exit(1)
    present = False
    for entry in entries:
        if not isinstance(entry, dict):
            continue
        kept = []
        for h in entry.get("hooks") or []:
            cmd = h.get("command", "") if isinstance(h, dict) else ""
            if f"lore hook {name}" in cmd:
                if present:
                    notes.append(f"{event}: removed a duplicate lore hook")
                    continue
                present = True
            elif event == "SessionStart" and is_old_lore_hook(cmd):
                # The swap (LOR-10): the old hook's work is done by
                # `lore hook session-start`, which prints `lore context`.
                notes.append("SessionStart: swapped the old lore hook for `lore hook session-start`; it was:\n"
                             f"[lore]       {cmd}")
                if present:
                    continue
                h = {"type": "command", "command": command(name), "timeout": timeout}
                present = True
            kept.append(h)
        if "hooks" in entry:
            entry["hooks"] = kept
    # Matcher groups the swap emptied are dropped; everything else is kept as it was.
    hooks[event] = [e for e in entries if not (isinstance(e, dict) and "hooks" in e and not e["hooks"])]
    if not present:
        hooks[event].append({"hooks": [{"type": "command", "command": command(name), "timeout": timeout}]})
        notes.append(f"{event}: added `lore hook {name}`")

if json.dumps(settings, sort_keys=True) == before:
    print("[lore] Claude Code hooks already installed — nothing to change")
    sys.exit(0)

os.makedirs(os.path.dirname(settings_path), exist_ok=True)
if os.path.exists(settings_path):
    backup = f"{settings_path}.lore-backup-{time.strftime('%Y%m%d-%H%M%S')}"
    shutil.copy2(settings_path, backup)
    print(f"[lore] Backed up settings → {backup}")
fd, tmp = tempfile.mkstemp(dir=os.path.dirname(settings_path), prefix=".settings.json.lore-")
with os.fdopen(fd, "w") as f:
    json.dump(settings, f, indent=2)
    f.write("\n")
if os.path.exists(settings_path):
    shutil.copymode(settings_path, tmp)
os.replace(tmp, settings_path)

for n in notes:
    print(f"[lore]   {n}")
print(f"[lore] Claude Code hooks installed → {settings_path}")
PYEOF

  # Also copy the lore skill to ~/.claude/skills/
  local claude_skill_dir="$claude_dir/skills/lore"
  local skill_source=""

  # Prefer local source if running from the repo; fall back to download
  if [ -f "$SCRIPT_DIR/skills/lore/SKILL.md" ]; then
    skill_source="$SCRIPT_DIR/skills/lore/SKILL.md"
  else
    echo "[lore] Downloading lore skill..."
    local tmp_skill="/tmp/lore_SKILL.md"
    if curl -fsSL "https://raw.githubusercontent.com/joabeliot/lore/main/skills/lore/SKILL.md" -o "$tmp_skill" 2>/dev/null; then
      skill_source="$tmp_skill"
    else
      echo "[lore] Warning: could not download lore skill — install manually with --skill-dir"
    fi
  fi

  if [ -n "$skill_source" ]; then
    mkdir -p "$claude_skill_dir"
    cp "$skill_source" "$claude_skill_dir/SKILL.md"
    echo "[lore] Skill installed → $claude_skill_dir/SKILL.md"
  fi

  echo ""
  echo "[lore] Tip: so lore's log files never merge-conflict, run in each project:"
  echo "[lore]   ./install.sh --merge-union <project>     (adds merge=union for lore/log to .gitattributes)"
  echo ""
  verify_claude
}

# The session log is one file per session, so it does not conflict. The month
# files (lore/log/YYYY-MM.md) and CHANGELOG.md are shared and append-only:
# `merge=union` keeps both sides' lines instead of raising a conflict.
install_merge_union() {
  local attrs="$UNION_DIR/.gitattributes"
  if [ ! -d "$UNION_DIR/lore" ]; then
    echo "[lore] Error: $UNION_DIR has no lore/ folder."
    exit 1
  fi
  local added=false
  for line in "lore/log/*.md merge=union" "lore/log/sessions/**/*.md merge=union" "lore/CHANGELOG.md merge=union"; do
    if ! grep -qxF "$line" "$attrs" 2>/dev/null; then
      [ -s "$attrs" ] && [ -n "$(tail -c1 "$attrs")" ] && echo "" >> "$attrs"
      echo "$line" >> "$attrs"
      added=true
    fi
  done
  if [ "$added" = true ]; then
    echo "[lore] merge=union for lore's logs → $attrs (commit it)"
  else
    echo "[lore] $attrs already has merge=union for lore's logs (skipped)"
  fi
}

# Parse flags
while [[ $# -gt 0 ]]; do
  case "$1" in
    --skill-dir)
      SKILL_DIR="$2"; shift 2 ;;
    --skill)
      SKILL_NAME="$2"; shift 2 ;;
    --hooks)
      PROJECT_DIR="$2"; shift 2 ;;
    --merge-union)
      UNION_DIR="$2"; shift 2 ;;
    --claude)
      INSTALL_CLAUDE=true; shift ;;
    --verify)
      VERIFY_CLAUDE=true; shift ;;
    --help|-h)
      usage ;;
    *)
      echo "[lore] Unknown flag: $1. Run ./install.sh --help for usage." >&2
      exit 1 ;;
  esac
done

# --verify: read-only check, exits immediately
if [ "$VERIFY_CLAUDE" = true ]; then
  verify_claude
  exit $?
fi

# Default: install CLI, then auto-wire Claude Code if detected
if [ -z "$SKILL_DIR" ] && [ -z "$PROJECT_DIR" ] && [ -z "$UNION_DIR" ] && [ "$INSTALL_CLAUDE" = false ]; then
  install_cli
  install_shell_function
  install_claude
  echo "[lore] Done! Run 'lore --help' to get started."
  echo "[lore] Restart your shell or run: source ~/.zshrc"
  exit 0
fi

# Install requested components
if [ "$INSTALL_CLAUDE" = true ]; then
  install_claude
  DID_SOMETHING=true
fi

if [ "$VERIFY_CLAUDE" = true ]; then
  verify_claude
  DID_SOMETHING=true
fi

if [ -n "$SKILL_DIR" ]; then
  install_skill "$SKILL_NAME"
  DID_SOMETHING=true
fi

if [ -n "$PROJECT_DIR" ]; then
  install_hooks
  DID_SOMETHING=true
fi

if [ -n "$UNION_DIR" ]; then
  install_merge_union
  DID_SOMETHING=true
fi

if [ "$DID_SOMETHING" = false ]; then
  echo "[lore] Nothing to install. Run ./install.sh --help for usage."
  exit 1
fi

echo "[lore] Done!"
