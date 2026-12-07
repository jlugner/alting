#!/usr/bin/env bash
set -euo pipefail

# Alting macOS installer: installs Alting.app into /Applications and `alting` CLI+TUI into ~/.local/bin.
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install-mac.sh | bash
#   curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install-mac.sh | bash -s -- --app-only

REPO="${ALTING_REPO:-jlugner/alting}"
VERSION="${ALTING_VERSION:-latest}"
APP_DIR="${ALTING_APP_DIR:-/Applications}"
BIN_DIR="${ALTING_INSTALL_DIR:-$HOME/.local/bin}"
INSTALL_APP=1
INSTALL_CLI=1
FROM_SOURCE=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --app-only)
      INSTALL_CLI=0
      shift
      ;;
    --cli-only)
      INSTALL_APP=0
      shift
      ;;
    --from-source)
      FROM_SOURCE=1
      shift
      ;;
    --version)
      VERSION="$2"
      shift 2
      ;;
    --app-dir)
      APP_DIR="$2"
      shift 2
      ;;
    --bin-dir)
      BIN_DIR="$2"
      shift 2
      ;;
    --repo)
      REPO="$2"
      shift 2
      ;;
    -h|--help)
      cat <<'EOF'
Install Alting.app (macOS desktop client) and the `alting` CLI + TUI.

Options:
  --app-only          Only install Alting.app
  --cli-only          Only install the `alting` CLI + TUI binary
  --from-source       Build locally from source instead of downloading release artifacts
  --version <tag>     Release tag to install, e.g. v0.1.4 (default: latest)
  --app-dir <path>    Applications directory (default: /Applications)
  --bin-dir <path>    CLI install directory (default: ~/.local/bin)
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

[[ "$(uname -s)" == "Darwin" ]] || { echo "This installer is for macOS. Use scripts/install.sh on Linux." >&2; exit 1; }

log() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33mwarn:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

resolve_zip_url() {
  local api_url
  if [[ "$VERSION" == "latest" ]]; then
    api_url="https://api.github.com/repos/${REPO}/releases/latest"
  else
    api_url="https://api.github.com/repos/${REPO}/releases/tags/${VERSION}"
  fi
  curl -fsSL "$api_url" | python3 -c '
import json, sys
data = json.load(sys.stdin)
for asset in data.get("assets", []):
    name = asset.get("name", "")
    if name.startswith("Alting-") and name.endswith("-macos.zip"):
        print(asset["browser_download_url"])
        sys.exit(0)
sys.exit(1)
'
}

install_mac_app_prebuilt() {
  local zip_url
  zip_url="$(resolve_zip_url)" || return 1

  local tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN

  log "Downloading ${zip_url} ..."
  curl -fsSL --retry 2 "$zip_url" -o "${tmp}/Alting.zip"

  log "Extracting Alting.app..."
  ditto -xk "${tmp}/Alting.zip" "${tmp}/extract"
  [[ -d "${tmp}/extract/Alting.app" ]] || die "Alting.app not found inside release archive."

  # Stop running Alting if open so replacement is clean
  if pgrep -x AltingMac >/dev/null 2>&1; then
    warn "Closing running Alting app before replacing..."
    pkill -x AltingMac || true
    sleep 0.5
  fi

  mkdir -p "$APP_DIR"
  rm -rf "${APP_DIR}/Alting.app"
  ditto "${tmp}/extract/Alting.app" "${APP_DIR}/Alting.app"
  # Clear quarantine bit for ad-hoc signed community builds
  xattr -cr "${APP_DIR}/Alting.app" 2>/dev/null || true
  log "Installed ${APP_DIR}/Alting.app"
}

# Building Alting.app runs `xcodebuild -create-xcframework`, which needs the full
# Xcode app (the Command Line Tools are not enough) with first-launch setup done.
find_xcode_app() {
  local app
  app="$(mdfind "kMDItemCFBundleIdentifier == 'com.apple.dt.Xcode'" 2>/dev/null | head -n 1)"
  if [[ -z "$app" && -d /Applications/Xcode.app ]]; then
    app=/Applications/Xcode.app
  fi
  printf '%s' "$app"
}

ask_yes_no() {
  # stdin is the curl pipe, so read the answer from the terminal.
  local reply
  { printf '%s [y/N] ' "$1" >/dev/tty; } 2>/dev/null || return 1
  read -r reply </dev/tty || return 1
  [[ "$reply" =~ ^[Yy]([Ee][Ss])?$ ]]
}

ensure_xcode_ready() {
  local xcode_app dev_dir active_dir
  xcode_app="$(find_xcode_app)"
  if [[ -z "$xcode_app" ]]; then
    die "Alting.app needs the full Xcode app to build, and Xcode is not installed.
  1. Install Xcode from the App Store: https://apps.apple.com/app/xcode/id497799835
  2. Open Xcode once and let it install its components.
  3. Re-run this installer."
  fi

  dev_dir="${xcode_app}/Contents/Developer"
  active_dir="$(xcode-select -p 2>/dev/null || true)"
  # Any selected Xcode (not just the one found above) is fine once first launch is done.
  if [[ -n "$active_dir" && "$active_dir" != *CommandLineTools* ]] \
    && xcodebuild -checkFirstLaunchStatus >/dev/null 2>&1; then
    return 0
  fi

  if [[ -z "$active_dir" || "$active_dir" == *CommandLineTools* ]]; then
    warn "Alting.app needs the full Xcode app to build, and only the Command Line Tools are active."
  else
    warn "Xcode is installed but has not finished its first-launch setup."
  fi

  if ask_yes_no "Set up Xcode now? (requires sudo)"; then
    sudo xcode-select -s "$dev_dir"
    sudo xcodebuild -runFirstLaunch
    xcodebuild -checkFirstLaunchStatus >/dev/null 2>&1 || die "Xcode setup did not finish. Open ${xcode_app} once, then re-run this installer."
    log "Xcode is ready."
  else
    die "Set up Xcode, then re-run this installer:
  1. sudo xcode-select -s \"${dev_dir}\"
  2. sudo xcodebuild -runFirstLaunch"
  fi
}

install_mac_app_from_source() {
  command -v cargo >/dev/null 2>&1 || die "Rust/Cargo is required to build from source."
  command -v git >/dev/null 2>&1 || die "git is required to build from source."
  command -v swift >/dev/null 2>&1 || die "Xcode / Swift toolchain is required to build Alting.app."
  ensure_xcode_ready

  local tmp
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"' RETURN

  log "Cloning https://github.com/${REPO}.git ..."
  git clone --depth 1 "https://github.com/${REPO}.git" "${tmp}/alting"
  log "Building Alting.app via xtask..."
  (cd "${tmp}/alting" && cargo run -p xtask -- build-mac-app)

  mkdir -p "$APP_DIR"
  rm -rf "${APP_DIR}/Alting.app"
  ditto "${tmp}/alting/target/Alting.app" "${APP_DIR}/Alting.app"
  xattr -cr "${APP_DIR}/Alting.app" 2>/dev/null || true
  log "Built and installed ${APP_DIR}/Alting.app"
}

if [[ "$INSTALL_APP" -eq 1 ]]; then
  if [[ "$FROM_SOURCE" -eq 1 ]]; then
    install_mac_app_from_source
  else
    if ! install_mac_app_prebuilt; then
      warn "No prebuilt macOS zip found in release; falling back to source build."
      install_mac_app_from_source
    fi
  fi
fi

if [[ "$INSTALL_CLI" -eq 1 ]]; then
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" 2>/dev/null && pwd || true)"
  EXTRA_ARGS=(--dir "$BIN_DIR" --version "$VERSION" --repo "$REPO")
  [[ "$FROM_SOURCE" -eq 1 ]] && EXTRA_ARGS+=(--from-source)

  if [[ -n "$SCRIPT_DIR" && -f "${SCRIPT_DIR}/install.sh" ]]; then
    bash "${SCRIPT_DIR}/install.sh" "${EXTRA_ARGS[@]}"
  else
    curl -fsSL "https://raw.githubusercontent.com/${REPO}/main/scripts/install.sh" | bash -s -- "${EXTRA_ARGS[@]}"
  fi
fi

echo
if [[ "$INSTALL_APP" -eq 1 ]]; then
  log "Open the desktop app:  open ${APP_DIR}/Alting.app"
fi
if [[ "$INSTALL_CLI" -eq 1 ]]; then
  log "Launch the TUI:        alting --url https://<your-alting-server> tui"
fi
