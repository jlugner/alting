#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

HOST="${ALTING_HOST:-127.0.0.1}"
PORT="${ALTING_PORT:-8080}"
BIND_ADDR="${ALTING_BIND:-${HOST}:${PORT}}"
DB_PATH="${ALTING_DB:-$ROOT_DIR/target/alting.db}"
SERVER_BIN="$ROOT_DIR/target/debug/alting-server"
APP_BUNDLE="$ROOT_DIR/target/Alting.app"
APP_BIN="$APP_BUNDLE/Contents/MacOS/AltingMac"
LOG_FILE="$ROOT_DIR/target/alting-server.log"

FORCE_REBUILD=0
NO_BUILD=0

for arg in "$@"; do
  case "$arg" in
    --rebuild)
      FORCE_REBUILD=1
      ;;
    --no-build)
      NO_BUILD=1
      ;;
    -h|--help)
      echo "Usage: $0 [--rebuild | --no-build]"
      exit 0
      ;;
    *)
      echo "Unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

cd "$ROOT_DIR"

needs_server_build() {
  if [[ "$FORCE_REBUILD" -eq 1 ]] || [[ ! -x "$SERVER_BIN" ]]; then
    return 0
  fi
  if [[ -n "$(find "$ROOT_DIR/crates/server/src" "$ROOT_DIR/crates/protocol/src" "$ROOT_DIR/crates/mcp/src" -type f -newer "$SERVER_BIN" 2>/dev/null | head -n 1)" ]]; then
    return 0
  fi
  return 1
}

needs_app_build() {
  if [[ "$FORCE_REBUILD" -eq 1 ]] || [[ ! -d "$APP_BUNDLE" ]] || [[ ! -x "$APP_BIN" ]]; then
    return 0
  fi
  if [[ -n "$(find "$ROOT_DIR/apps/apple/Sources" "$ROOT_DIR/crates/client-core/src" "$ROOT_DIR/crates/protocol/src" -type f -newer "$APP_BIN" 2>/dev/null | head -n 1)" ]]; then
    return 0
  fi
  return 1
}

if [[ "$NO_BUILD" -eq 0 ]]; then
  if needs_server_build; then
    echo "Building alting-server..."
    cargo build -p alting-server
  else
    echo "alting-server is up to date."
  fi

  if needs_app_build; then
    echo "Building target/Alting.app..."
    cargo run -p xtask -- build-mac-app
  else
    echo "target/Alting.app is up to date."
  fi
fi

if [[ ! -x "$SERVER_BIN" ]]; then
  echo "Error: alting-server binary not found at $SERVER_BIN" >&2
  exit 1
fi

if [[ ! -d "$APP_BUNDLE" ]]; then
  echo "Error: Alting.app bundle not found at $APP_BUNDLE" >&2
  exit 1
fi

is_server_listening() {
  if command -v curl >/dev/null 2>&1; then
    curl -sf "http://${BIND_ADDR}/health" >/dev/null 2>&1 && return 0
  fi
  if command -v lsof >/dev/null 2>&1; then
    lsof -nP -iTCP:"${PORT}" -sTCP:LISTEN >/dev/null 2>&1 && return 0
  fi
  return 1
}

if is_server_listening; then
  echo "alting-server already listening on ${BIND_ADDR}"
else
  echo "Starting alting-server on ${BIND_ADDR} (db: ${DB_PATH})..."
  mkdir -p "$(dirname "$DB_PATH")" "$(dirname "$LOG_FILE")"
  ALTING_BIND="$BIND_ADDR" ALTING_DB="$DB_PATH" \
    nohup "$SERVER_BIN" >"$LOG_FILE" 2>&1 &
  SERVER_PID=$!

  for _ in $(seq 1 50); do
    if is_server_listening; then
      echo "alting-server ready (pid ${SERVER_PID}, logs: ${LOG_FILE})"
      break
    fi
    if ! kill -0 "$SERVER_PID" >/dev/null 2>&1; then
      echo "Error: alting-server exited early. See ${LOG_FILE}:" >&2
      tail -n 30 "$LOG_FILE" >&2 || true
      exit 1
    fi
    sleep 0.2
  done

  if ! is_server_listening; then
    echo "Error: timed out waiting for alting-server on ${BIND_ADDR}. See ${LOG_FILE}" >&2
    exit 1
  fi
fi

echo "Opening ${APP_BUNDLE}..."
open "$APP_BUNDLE"
