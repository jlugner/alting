#!/usr/bin/env bash
# Fail when agent-facing docs tell contributors to pass `cargo --offline`.
# Use `--locked` instead: an empty crate cache then still downloads, while
# Cargo.lock stays authoritative (see PR #15 / xtask --offline → --locked).
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

paths=(
  AGENTS.md
  CLAUDE.md
  .agents
  .claude
  .cursor
)

# Match cargo (or cargo run/build/test/check) invocations that pass --offline.
# Allow mentioning the flag in this script and in prose that forbids it.
pattern='cargo([ \t]+[a-z0-9_-]+)*[ \t]+[^\n]*--offline'

hits="$(
  rg -n --glob '!scripts/check-no-cargo-offline.sh' -e "$pattern" "${paths[@]}" 2>/dev/null || true
)"

if [[ -n "$hits" ]]; then
  cat >&2 <<'EOF'
Agent-facing docs still recommend `cargo ... --offline`.

That fails on a machine with an empty crate cache (exit 101) before the
binary exists. Use `--locked` instead so Cargo.lock is honored and missing
crates can still download.

Replace every `cargo … --offline` in AGENTS.md / CLAUDE.md / .agents /
.claude / .cursor with `cargo … --locked`.

Offending lines:
EOF
  printf '%s\n' "$hits" >&2
  exit 1
fi

echo "ok: no cargo --offline recommendations in agent-facing docs"
