#!/usr/bin/env bash
set -euo pipefail

# Alting CLI + TUI installer for Linux (Omarchy / Arch / Ubuntu / etc.) and macOS.
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install.sh | bash
#   curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install.sh | bash -s -- --from-source
#   curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install.sh | bash -s -- --dir /usr/local/bin

REPO="${ALTING_REPO:-jlugner/alting}"
INSTALL_DIR="${ALTING_INSTALL_DIR:-$HOME/.local/bin}"
VERSION="${ALTING_VERSION:-latest}"
FROM_SOURCE=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --from-source)
      FROM_SOURCE=1
      shift
      ;;
    --dir)
      INSTALL_DIR="$2"
      shift 2
      ;;
    --version)
      VERSION="$2"
      shift 2
      ;;
    --repo)
      REPO="$2"
      shift 2
      ;;
    -h|--help)
      cat <<'EOF'
Install the Alting CLI + TUI (`alting` / `alting tui`).

Options:
  --from-source       Build from source with Cargo instead of downloading a release binary
  --dir <path>        Install directory (default: ~/.local/bin)
  --version <tag>     Release tag to install, e.g. v0.1.4 (default: latest)
  --repo <owner/name> GitHub repository (default: jlugner/alting)
  -h, --help          Show this help
EOF
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
done

log() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarn:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

detect_target() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "${os}:${arch}" in
    Linux:x86_64)   echo "x86_64-unknown-linux-gnu" ;;
    Linux:aarch64|Linux:arm64) echo "aarch64-unknown-linux-gnu" ;;
    Darwin:arm64|Darwin:aarch64) echo "aarch64-apple-darwin" ;;
    Darwin:x86_64)  echo "x86_64-apple-darwin" ;;
    *)              echo "" ;;
  esac
}

install_prebuilt() {
  local target="$1"
  local asset="alting-${target}.tar.gz"
  local url
  if [[ "$VERSION" == "latest" ]]; then
    url="https://github.com/${REPO}/releases/latest/download/${asset}"
  else
    url="https://github.com/${REPO}/releases/download/${VERSION}/${asset}"
  fi

  local tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN

  log "Checking for prebuilt binary (${asset})..."
  if ! curl -fsSL --retry 2 "$url" -o "${tmp}/${asset}" 2>/dev/null; then
    return 1
  fi

  tar -xzf "${tmp}/${asset}" -C "$tmp"
  local bin
  bin="$(find "$tmp" -type f -name alting -perm -u+x | head -n 1 || true)"
  if [[ -z "$bin" ]]; then
    bin="$(find "$tmp" -type f -name alting | head -n 1 || true)"
  fi
  [[ -n "$bin" ]] || return 1

  mkdir -p "$INSTALL_DIR"
  install -m 0755 "$bin" "${INSTALL_DIR}/alting"
  log "Installed prebuilt alting to ${INSTALL_DIR}/alting"
  return 0
}

install_from_source() {
  command -v cargo >/dev/null 2>&1 || die "Rust/Cargo is required to build from source. Install via https://rustup.rs (or pacman -S rustup) and re-run."
  command -v git >/dev/null 2>&1 || die "git is required to build from source."

  local tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN

  log "Cloning https://github.com/${REPO}.git ..."
  if [[ "$VERSION" == "latest" ]]; then
    git clone --depth 1 "https://github.com/${REPO}.git" "${tmp}/alting"
  else
    git clone --depth 1 --branch "$VERSION" "https://github.com/${REPO}.git" "${tmp}/alting"
  fi

  log "Building alting CLI + TUI in release mode (this may take 1-2 minutes)..."
  (cd "${tmp}/alting" && cargo build --release -p alting --locked)

  mkdir -p "$INSTALL_DIR"
  install -m 0755 "${tmp}/alting/target/release/alting" "${INSTALL_DIR}/alting"
  log "Built and installed alting to ${INSTALL_DIR}/alting"
}

TARGET="$(detect_target)"

if [[ "$FROM_SOURCE" -eq 0 && -n "$TARGET" ]]; then
  if ! install_prebuilt "$TARGET"; then
    warn "No prebuilt release asset found yet for ${TARGET}; falling back to building from source."
    install_from_source
  fi
else
  install_from_source
fi

echo
log "Done! Installed: $("${INSTALL_DIR}/alting" --version 2>/dev/null || echo "${INSTALL_DIR}/alting")"
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    warn "${INSTALL_DIR} is not on your PATH."
    echo "  Add to your shell profile (~/.bashrc or ~/.zshrc):"
    echo "    export PATH=\"${INSTALL_DIR}:\$PATH\""
    ;;
esac

echo
echo "Launch the TUI:"
echo "  alting --url https://<your-alting-server> tui"
echo
echo "(First run opens an interactive Sign In dialog and saves credentials to ~/.config/alting/config.toml)"
