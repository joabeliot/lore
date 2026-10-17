#!/bin/sh
# lore post-commit hook: append this commit to lore/CHANGELOG.md.
# Installed per project by `./install.sh --hooks <project>`. The changelog
# change is left uncommitted on purpose: it rides along with the next commit.
root=$(git rev-parse --show-toplevel 2>/dev/null) || exit 0
[ -d "$root/lore" ] || exit 0
f="$root/lore/CHANGELOG.md"
[ -f "$f" ] || printf '# Changelog\n\n' > "$f"
{
  printf '## %s — %s — %s\n' "$(git log -1 --format=%cd --date=format:'%Y-%m-%d %H:%M')" "$(git log -1 --format=%h)" "$(git log -1 --format=%s)"
  body=$(git log -1 --format=%b)
  [ -n "$body" ] && printf '%s\n' "$body"
  printf '\n---\n\n'
} >> "$f"
exit 0
