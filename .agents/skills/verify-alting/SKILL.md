---
name: verify-alting
description: Isolated end-to-end verification runbook for Alting (alting-server, alting CLI, AltingMac desktop UI, and AltingIOS in the iOS Simulator) using dedicated ports 18080/18088, temporary data directories, deterministic UI driving, Retina screenshot inspection, layout audits, and performance benchmarks.
---

# Verify Alting

Verify changes across `alting-server`, `alting` CLI, and `AltingMac` against an isolated local stack without touching any live workspace.

**Isolation & Safety Rules:**
- **NEVER** connect to, inspect, or kill port `8080`.
- **NEVER** touch `target/alting.db` or `~/Library/Application Support/Alting`.
- Always run on dedicated ports `127.0.0.1:18080` (`alting-server` with `--db /tmp/alting-verify-env/alting.db`) and `127.0.0.1:18088` (`AltingMac` launched backgrounded with `--data-dir /tmp/alting-verify-env/ui-data`; never steals focus).
- Store all verification proof artifacts under `/tmp/alting-verify-artifacts/` (outside `/tmp/alting-verify-env/`) so `stop --clean` never deletes evidence.

## Launch

Build the binaries if code changed:

```bash
# 1. Build server + CLI
cargo build -p alting-server -p alting --offline

# 2. If Rust/UniFFI exports changed, rebuild XCFramework + Swift bindings
cargo run -p xtask --offline -- build-xcframework

# 3. Build & ad-hoc sign target/Alting.app
cargo run -p xtask --offline -- build-mac-app
```

Start a fresh isolated stack and seed baseline data:

```bash
# Start fresh isolated alting-server (:18080) and AltingMac (:18088)
.agents/skills/verify-alting/scripts/verify-env.sh start --fresh

# Bootstrap owner account in AltingMac and seed 6 channels, 250 messages, 15 threads
.agents/skills/verify-alting/scripts/verify-env.sh seed
```

Readiness means the workspace is usable, not only that HTTP `/health` answers:
- After `start --fresh` alone (before `seed`), `AltingMac` opens to the empty-state onboarding sheet (`open_sheets.onboarding: true`).
- After `seed`, `target/debug/alting ui --port 18088 state` must show a non-null `active_workspace_id`, `"connection_status": "connected"`, `channels_count >= 6`, and `"selected_channel_name": "general"`.

Always tear down the isolated stack when finished (including after a failed run) with `.agents/skills/verify-alting/scripts/verify-env.sh stop` or `stop --clean`.

## Doctor

Run one read-only check before driving features or whenever anything looks off:

```bash
.agents/skills/verify-alting/scripts/verify-env.sh doctor
```

Manual equivalent:

```bash
curl -fsS http://127.0.0.1:18080/health
target/debug/alting ui --port 18088 health
target/debug/alting ui --port 18088 state
```

Pass criteria:
- Server `/health` returns `{"ok":true,...}`.
- UI `health` returns `"ok": true` and `"connection_status": "connected"`.
- UI `state` returns non-null `active_workspace_id`, `"connection_status": "connected"`, `"error_banner": null`, and `"layout_warnings": []`.

## Drive

Drive `AltingMac` deterministically through `target/debug/alting ui --port 18088 act ...` and `perf`:

```bash
# Switch channels & open Direct Messages
target/debug/alting ui --port 18088 act select-channel general
target/debug/alting ui --port 18088 act select-channel engineering
target/debug/alting ui --port 18088 act raw '{"action":"open_dm","target_principal":"@grok"}'

# Send a top-level message or thread reply
target/debug/alting ui --port 18088 act send --body "Verification check message"
target/debug/alting ui --port 18088 act open-thread <message_id>
target/debug/alting ui --port 18088 act send --body "Thread reply check" --thread <message_id>

# Pins & Inspector
target/debug/alting ui --port 18088 act pin <message_id>
target/debug/alting ui --port 18088 act open-pins
target/debug/alting ui --port 18088 act close-inspector

# Sheets & Quick Switcher
target/debug/alting ui --port 18088 act open-sheet connect_bot
target/debug/alting ui --port 18088 act open-sheet quick_switcher
target/debug/alting ui --port 18088 act quick-search "SQLite"
target/debug/alting ui --port 18088 act open-sheet none

# Reactions & Prompts
target/debug/alting ui --port 18088 act react --message <message_id> --emoji "🚀"
target/debug/alting ui --port 18088 act resolve-prompt --prompt-id <prompt_id> --option approve --comment "Verified"

# Window resize, appearance & perf bar sweep
target/debug/alting ui --port 18088 act resize 1320 840
target/debug/alting ui --port 18088 act appearance dark
target/debug/alting ui --port 18088 perf
```

See [features/README.md](features/README.md) for the maintained feature map and per-feature verification recipes.

### iOS (AltingIOS in the Simulator)

The iOS app exposes the same automation API on its own port (`18089` for iPhone, `18090` for iPad), so every `act`/`state`/`screenshot`/`perf` command above works with `--port 18089`. Build with `cargo run -p xtask --offline -- build-ios-app`, then launch with `target/debug/alting ui --port 18089 launch --ios [--simulator "<name or UDID>"] --data-dir /tmp/alting-verify-env/ios-data` and sign in with `act login`. iOS-only commands: `elements [--interactive]`, `act tap <label> | --identifier <id>`, `act back`, `act dynamic-type <size>`. See [features/ios-client.md](features/ios-client.md).

## Evidence

Proof standards:
- Exercise the real user path (UI actions, CLI commands, and `/api/v1/...` or `/mcp` endpoints), not internal setters or test-only shortcuts.
- Capture both the action and the resulting state (`alting ui --port 18088 state` and/or CLI/HTTP readback), not just the final screen.
- Verify side effects (persisted messages, reactions, pins, resolved prompts, workspace/channel counts, `servers.json` isolated inside `/tmp/alting-verify-env/ui-data/`) alongside visible UI state.
- Save all durable proof artifacts under `/tmp/alting-verify-artifacts/` (outside `/tmp/alting-verify-env/`) so `stop --clean` never deletes evidence.

Capture Retina PNG screenshots (attached sheets are composited automatically) and inspect every PNG with `read_file`:

```bash
mkdir -p /tmp/alting-verify-artifacts

# Channel timeline (dark + light)
target/debug/alting ui --port 18088 act select-channel general
target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/general-dark.png --appearance dark --width 1320 --height 840
target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/general-light.png --appearance light --width 1320 --height 840

# Thread inspector
target/debug/alting ui --port 18088 act open-thread <message_id>
target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/thread-dark.png --appearance dark --width 1360 --height 840
target/debug/alting ui --port 18088 act close-inspector

# Connect Bot sheet
target/debug/alting ui --port 18088 act open-sheet connect_bot
target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/connect-bot-dark.png --appearance dark --width 1320 --height 840
target/debug/alting ui --port 18088 act open-sheet none

# Quick Switcher search sheet (wait for 120ms debounce + FTS5 RPC)
target/debug/alting ui --port 18088 act quick-search "SQLite"
sleep 0.35
target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/quick-switcher-dark.png --appearance dark --width 1320 --height 840
target/debug/alting ui --port 18088 act open-sheet none
```

Verify on every run:
1. `target/debug/alting ui --port 18088 state` reports `"layout_warnings": []` and `"error_banner": null` on every tested screen and sheet.
2. Every captured PNG opened with `read_file` shows non-blank rendering, crisp typography, proper contrast in dark/light appearances, and zero clipping or overlap.
3. Side effects are confirmed via `alting ui --port 18088 state` or CLI/HTTP readback (`alting search`, `alting agent list`, `curl` GET).
4. `target/debug/alting ui --port 18088 perf` meets the perf bar (see [features/visual-and-perf-bar.md](features/visual-and-perf-bar.md)):
   - `rss_mb <= 250`
   - `channel_switch.p95_ms <= 50`
   - `scroll_sweep.p95_frame_ms <= 8.3` (120 Hz budget; must stay `<= 16.7` for 60 Hz)
   - `scroll_sweep.frames_over_16_7ms: 0` target (investigate regressions if `> 0`)

## Cleanup

Always terminate the isolated stack when verification completes (or after a failed attempt):

```bash
.agents/skills/verify-alting/scripts/verify-env.sh stop
# Or also wipe temporary DB, logs, and ui-data under /tmp/alting-verify-env:
.agents/skills/verify-alting/scripts/verify-env.sh stop --clean
```

`stop` sends `act quit` to `AltingMac` and terminates only the tracked PIDs recorded in `/tmp/alting-verify-env/ui.pid` and `/tmp/alting-verify-env/server.pid` (never kills by process name). `stop --clean` removes `/tmp/alting-verify-env/` while preserving `/tmp/alting-verify-artifacts/`.

## Helpers

The executable helper [.agents/skills/verify-alting/scripts/verify-env.sh](scripts/verify-env.sh) (`chmod +x` verified) manages the isolated stack:

```bash
.agents/skills/verify-alting/scripts/verify-env.sh start [--fresh]
.agents/skills/verify-alting/scripts/verify-env.sh seed
.agents/skills/verify-alting/scripts/verify-env.sh doctor
.agents/skills/verify-alting/scripts/verify-env.sh stop [--clean]
```

Subcommands:
- `start [--fresh]` — stops any prior tracked verify instance (`--fresh` wipes `/tmp/alting-verify-env` first), starts `alting-server` on `:18080`, waits for `/health`, and launches backgrounded `AltingMac` on `:18088`.
- `seed` — bootstraps (or logs in) the owner account in `AltingMac`, reads the saved token from `/tmp/alting-verify-env/ui-data/servers.json`, runs `alting bench seed`, relaunches `AltingMac` with the same `--data-dir` so seeded channels and bots load cleanly, and selects `#general`.
- `doctor` — checks server `/health`, UI `health`, UI `state`, `error_banner == null`, and `layout_warnings == []`.
- `stop [--clean]` — quits `AltingMac` and stops the tracked server/UI PIDs (`--clean` deletes `/tmp/alting-verify-env`, leaving `/tmp/alting-verify-artifacts/` intact).

Environment variables:
- `ALTING_VERIFY_SERVER_PORT` (default `18080`; refuses `8080`)
- `ALTING_VERIFY_UI_PORT` (default `18088`; refuses `8080`)
- `ALTING_VERIFY_DIR` (default `/tmp/alting-verify-env`; refuses `target/` and `~/Library/Application Support/Alting`)
- `ALTING_SERVER_BIN` (default `target/debug/alting-server`)
- `ALTING_CLI_BIN` (default `target/debug/alting`)
- `ALTING_APP_BIN` (default `target/Alting.app/Contents/MacOS/AltingMac`)
- `ALTING_VERIFY_USER` (default `dev`)
- `ALTING_VERIFY_PASS` (default `password123`)
- `ALTING_VERIFY_DISPLAY` (default `Verify Owner`)
- `ALTING_VERIFY_CHANNELS` (default `6`)
- `ALTING_VERIFY_MESSAGES` (default `250`)
- `ALTING_VERIFY_THREADS` (default `15`)
