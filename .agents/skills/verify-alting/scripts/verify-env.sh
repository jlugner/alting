#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../../.." && pwd)"

SERVER_PORT="${ALTING_VERIFY_SERVER_PORT:-18080}"
UI_PORT="${ALTING_VERIFY_UI_PORT:-18088}"
VERIFY_DIR="${ALTING_VERIFY_DIR:-/tmp/alting-verify-env}"

SERVER_BIN="${ALTING_SERVER_BIN:-$REPO_ROOT/target/debug/alting-server}"
CLI_BIN="${ALTING_CLI_BIN:-$REPO_ROOT/target/debug/alting}"
APP_BIN="${ALTING_APP_BIN:-$REPO_ROOT/target/Alting.app/Contents/MacOS/AltingMac}"

DB_PATH="$VERIFY_DIR/alting.db"
UI_DATA_DIR="$VERIFY_DIR/ui-data"
SERVER_LOG="$VERIFY_DIR/server.log"
SERVER_PID_FILE="$VERIFY_DIR/server.pid"
UI_PID_FILE="$VERIFY_DIR/ui.pid"

VERIFY_USER="${ALTING_VERIFY_USER:-dev}"
VERIFY_PASS="${ALTING_VERIFY_PASS:-password123}"
VERIFY_DISPLAY="${ALTING_VERIFY_DISPLAY:-Verify Owner}"
SEED_CHANNELS="${ALTING_VERIFY_CHANNELS:-6}"
SEED_MESSAGES="${ALTING_VERIFY_MESSAGES:-250}"
SEED_THREADS="${ALTING_VERIFY_THREADS:-15}"

guard_safety() {
  if [[ "$SERVER_PORT" == "8080" || "$UI_PORT" == "8080" ]]; then
    echo "ERROR: Refusing to run on live port 8080. Use isolated ports (default 18080/18088)." >&2
    exit 1
  fi
  if [[ "$VERIFY_DIR" == *"Library/Application Support/Alting"* || "$VERIFY_DIR" == "$REPO_ROOT/target"* ]]; then
    echo "ERROR: Refusing to use live data directory '$VERIFY_DIR'." >&2
    exit 1
  fi
}

require_binaries() {
  local missing=0
  for bin in "$SERVER_BIN" "$CLI_BIN" "$APP_BIN"; do
    if [[ ! -x "$bin" ]]; then
      echo "ERROR: Missing executable '$bin'" >&2
      missing=1
    fi
  done
  if [[ "$missing" -ne 0 ]]; then
    echo "Build first:" >&2
    echo "  cargo build -p alting-server -p alting --offline" >&2
    echo "  cargo run -p xtask --offline -- build-mac-app" >&2
    exit 1
  fi
}

pid_alive() {
  local pid="$1"
  [[ -n "$pid" ]] && kill -0 "$pid" 2>/dev/null
}

read_pid() {
  local file="$1"
  if [[ -f "$file" ]]; then
    tr -d '[:space:]' <"$file"
  fi
}

wait_for_server() {
  local url="http://127.0.0.1:${SERVER_PORT}/health"
  for _ in $(seq 1 50); do
    if curl -fsS "$url" >/dev/null 2>&1; then
      return 0
    fi
    if [[ -f "$SERVER_PID_FILE" ]]; then
      local pid
      pid="$(read_pid "$SERVER_PID_FILE")"
      if ! pid_alive "$pid"; then
        echo "ERROR: alting-server exited early. Log:" >&2
        cat "$SERVER_LOG" >&2 || true
        return 1
      fi
    fi
    sleep 0.1
  done
  echo "ERROR: Timed out waiting for $url" >&2
  return 1
}

cmd_start() {
  guard_safety
  require_binaries

  local fresh=0
  if [[ "${1:-}" == "--fresh" ]]; then
    fresh=1
  fi

  if [[ "$fresh" -eq 1 ]]; then
    cmd_stop --clean >/dev/null 2>&1 || true
  else
    cmd_stop >/dev/null 2>&1 || true
  fi

  mkdir -p "$VERIFY_DIR" "$UI_DATA_DIR"

  "$SERVER_BIN" --bind "127.0.0.1:${SERVER_PORT}" --db "$DB_PATH" >"$SERVER_LOG" 2>&1 &
  local server_pid=$!
  echo "$server_pid" >"$SERVER_PID_FILE"

  wait_for_server

  local launch_json
  launch_json="$("$CLI_BIN" ui launch --port "$UI_PORT" --app-bin "$APP_BIN" --data-dir "$UI_DATA_DIR")"

  local ui_pid
  ui_pid="$(python3 -c 'import json,sys; print(json.load(sys.stdin).get("pid",""))' <<<"$launch_json")"
  if [[ -n "$ui_pid" ]]; then
    echo "$ui_pid" >"$UI_PID_FILE"
  fi

  echo "Isolated Alting stack started:"
  echo "  server : http://127.0.0.1:${SERVER_PORT} (pid=$(read_pid "$SERVER_PID_FILE"), db=$DB_PATH)"
  echo "  ui     : http://127.0.0.1:${UI_PORT} (pid=${ui_pid:-unknown}, data_dir=$UI_DATA_DIR)"
}

cmd_seed() {
  guard_safety
  require_binaries

  local server_url="http://127.0.0.1:${SERVER_PORT}"
  local state_json
  state_json="$("$CLI_BIN" ui --port "$UI_PORT" state)"

  local has_workspace
  has_workspace="$(python3 -c 'import json,sys; print("yes" if json.load(sys.stdin).get("active_workspace_id") else "no")' <<<"$state_json")"

  if [[ "$has_workspace" == "no" ]]; then
    if ! "$CLI_BIN" ui --port "$UI_PORT" act bootstrap \
      --url "$server_url" \
      --username "$VERIFY_USER" \
      --password "$VERIFY_PASS" \
      --display-name "$VERIFY_DISPLAY" >/dev/null 2>&1; then
      "$CLI_BIN" ui --port "$UI_PORT" act login \
        --url "$server_url" \
        --username "$VERIFY_USER" \
        --password "$VERIFY_PASS" >/dev/null
    fi
  fi

  local servers_file="$UI_DATA_DIR/servers.json"
  local token=""
  if [[ -f "$servers_file" ]]; then
    token="$(python3 -c '
import json, sys
with open(sys.argv[1]) as f:
    servers = json.load(f)
url = sys.argv[2].rstrip("/")
for s in servers:
    if s.get("url", "").rstrip("/") == url:
        print(s.get("token", ""))
        break
' "$servers_file" "$server_url")"
  fi

  if [[ -z "$token" ]]; then
    echo "ERROR: Could not read auth token from $servers_file" >&2
    exit 1
  fi

  "$CLI_BIN" --url "$server_url" --token "$token" bench seed \
    --channels "$SEED_CHANNELS" \
    --messages "$SEED_MESSAGES" \
    --threads "$SEED_THREADS"

  # Relaunch AltingMac with the same --data-dir so WorkspaceStore.refreshAll()
  # picks up newly seeded channels and bots (@grok, @claw-ops) cleanly.
  "$CLI_BIN" ui --port "$UI_PORT" act quit >/dev/null 2>&1 || true
  for _ in $(seq 1 30); do
    if ! curl -fsS "http://127.0.0.1:${UI_PORT}/ui/health" >/dev/null 2>&1; then
      break
    fi
    sleep 0.1
  done
  local relaunch_json
  relaunch_json="$("$CLI_BIN" ui launch --port "$UI_PORT" --app-bin "$APP_BIN" --data-dir "$UI_DATA_DIR")"
  local ui_pid
  ui_pid="$(python3 -c 'import json,sys; print(json.load(sys.stdin).get("pid",""))' <<<"$relaunch_json")"
  if [[ -n "$ui_pid" ]]; then
    echo "$ui_pid" >"$UI_PID_FILE"
  fi
  sleep 0.5
  "$CLI_BIN" ui --port "$UI_PORT" act select-channel general >/dev/null 2>&1 || true
  echo "Seeded stack and selected #general."
}

cmd_doctor() {
  guard_safety
  local failed=0

  echo "== Server Health (127.0.0.1:${SERVER_PORT}) =="
  if curl -fsS "http://127.0.0.1:${SERVER_PORT}/health"; then
    echo ""
  else
    echo "FAIL: alting-server not reachable on 127.0.0.1:${SERVER_PORT}" >&2
    failed=1
  fi

  echo "== UI Health (127.0.0.1:${UI_PORT}) =="
  if "$CLI_BIN" ui --port "$UI_PORT" health; then
    :
  else
    echo "FAIL: AltingMac automation server not reachable on 127.0.0.1:${UI_PORT}" >&2
    failed=1
  fi

  echo "== UI State & Layout Audit =="
  local state_json
  if state_json="$("$CLI_BIN" ui --port "$UI_PORT" state)"; then
    python3 -c '
import json, sys
s = json.load(sys.stdin)
warnings = s.get("layout_warnings", [])
conn = s.get("connection_status")
err = s.get("error_banner")
print(json.dumps({
    "active_workspace_id": s.get("active_workspace_id"),
    "selected_channel_name": s.get("selected_channel_name"),
    "connection_status": conn,
    "channels_count": s.get("channels_count"),
    "agents_count": s.get("agents_count"),
    "messages_count": s.get("messages_count"),
    "error_banner": err,
    "layout_warnings_count": len(warnings),
    "layout_warnings": warnings,
}, indent=2))
if warnings:
    sys.exit(2)
if err:
    sys.exit(3)
' <<<"$state_json" || failed=1
  else
    failed=1
  fi

  return "$failed"
}

cmd_stop() {
  guard_safety
  local clean=0
  if [[ "${1:-}" == "--clean" ]]; then
    clean=1
  fi

  if curl -fsS "http://127.0.0.1:${UI_PORT}/ui/health" >/dev/null 2>&1; then
    "$CLI_BIN" ui --port "$UI_PORT" act quit >/dev/null 2>&1 || true
    for _ in $(seq 1 30); do
      if ! curl -fsS "http://127.0.0.1:${UI_PORT}/ui/health" >/dev/null 2>&1; then
        break
      fi
      sleep 0.1
    done
  fi

  if [[ -f "$UI_PID_FILE" ]]; then
    local ui_pid
    ui_pid="$(read_pid "$UI_PID_FILE")"
    if pid_alive "$ui_pid"; then
      kill -TERM "$ui_pid" 2>/dev/null || true
      sleep 0.5
      if pid_alive "$ui_pid"; then
        kill -KILL "$ui_pid" 2>/dev/null || true
      fi
    fi
    rm -f "$UI_PID_FILE"
  fi

  if [[ -f "$SERVER_PID_FILE" ]]; then
    local server_pid
    server_pid="$(read_pid "$SERVER_PID_FILE")"
    if pid_alive "$server_pid"; then
      kill -TERM "$server_pid" 2>/dev/null || true
      for _ in $(seq 1 30); do
        if ! pid_alive "$server_pid"; then
          break
        fi
        sleep 0.1
      done
      if pid_alive "$server_pid"; then
        kill -KILL "$server_pid" 2>/dev/null || true
      fi
    fi
    rm -f "$SERVER_PID_FILE"
  fi

  if [[ "$clean" -eq 1 ]]; then
    rm -rf "$VERIFY_DIR"
    echo "Stopped isolated stack and removed $VERIFY_DIR."
  else
    echo "Stopped isolated stack."
  fi
}

usage() {
  cat <<EOF
Usage: $(basename "$0") <command> [options]

Commands:
  start [--fresh]   Start isolated alting-server (:$SERVER_PORT) and AltingMac (:$UI_PORT)
  seed              Bootstrap owner in AltingMac and run 'alting bench seed'
  doctor            Verify server health, UI health, connection state, and layout_warnings == []
  stop [--clean]    Quit AltingMac and stop alting-server (--clean removes $VERIFY_DIR)
EOF
}

case "${1:-}" in
  start)
    shift
    cmd_start "$@"
    ;;
  seed)
    shift
    cmd_seed "$@"
    ;;
  doctor)
    shift
    cmd_doctor "$@"
    ;;
  stop)
    shift
    cmd_stop "$@"
    ;;
  -h|--help|"")
    usage
    exit 0
    ;;
  *)
    echo "Unknown command: $1" >&2
    usage >&2
    exit 1
    ;;
esac
