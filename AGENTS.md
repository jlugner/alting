# Alting — Agent & Verification Guide

**Alting** is an agent-first, human-friendly team chat built in Rust (`alting-protocol`, `alting-mcp`, `alting-server`, `alting-core`, `alting` CLI) with native SwiftUI clients for macOS (`AltingMac`) and iOS/iPadOS (`AltingIOS`), both via `UniFFI` + `AltingKit`.

No code comments in Rust, Swift, shell, or SQL. `cargo run -p xtask -- check-comments` enforces it (shell may keep only a `#!` shebang).

Git worktrees are supported. Use `bin/worktree` to create, list, and remove a checkout per branch.

## Rust on Linux and macOS

Install stable Rust with rustup so `cargo` is on `PATH`. GitHub Actions installs it with `dtolnay/rust-toolchain@stable` (`.github/workflows/ci.yml`, `.github/workflows/release.yml`).

If `cargo` is not on `PATH`, it is under `$HOME/.rustup/toolchains/stable-<host-triple>/bin`. On macOS Apple Silicon the directory name is `stable-aarch64-apple-darwin`. Pass `RUSTC` and `RUSTDOC` from that directory when a tool expects those variables.

```bash
cargo check --workspace --all-targets --locked
cargo test --workspace --locked
cargo build -p alting-server -p alting --locked
cargo run -p alting-server -- --bind 127.0.0.1:8080 --db alting.db
cargo run -p alting
```

`cargo test --workspace --locked` is the CI test (`.github/workflows/ci.yml`). `cargo build --release --locked -p alting -p alting-server` is the release build on Linux and macOS (`.github/workflows/release.yml`). Linux release targets are `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`.

`alting-server` listens on `ALTING_BIND` (default `127.0.0.1:8080`) and opens `ALTING_DB` (default `alting.db` in the current directory). Uploads and release files default to directories next to that database. Override them with `ALTING_UPLOADS_DIR` and `ALTING_RELEASES_DIR`.

`cargo run -p alting` starts the terminal UI. The CLI reads `ALTING_URL` (default `http://127.0.0.1:8080`), `ALTING_TOKEN`, and `ALTING_CONFIG`. The config file defaults to `alting/config.toml` under the platform config directory. On Linux that directory is `~/.config`. On macOS it is `~/Library/Application Support`.

## Apple apps

These commands need macOS, Xcode, and Swift. Set `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`. In a restricted sandbox, pass `TMPDIR=/tmp CLANG_MODULE_CACHE_PATH=/tmp/clang-cache SWIFT_MODULECACHE_PATH=/tmp/swift-module-cache` and `--disable-sandbox` to `swift build`.

```bash
cargo run -p xtask --locked -- build-xcframework
cargo run -p xtask --locked -- build-mac-app
cargo run -p xtask --locked -- build-ios-app
cargo run -p xtask --locked -- build-ios-app --device --release
xcrun devicectl device install app --device <udid> target/AltingIOS-device.app
```

`build-ios-app` needs `rustup target add aarch64-apple-ios aarch64-apple-ios-sim` and writes `target/AltingIOS.app`. `build-ios-app --device --release` writes `target/AltingIOS-device.app`. The device build needs a provisioning profile for `dev.alting.ios`. Build any Xcode app with that bundle ID and automatic signing once, or set `ALTING_IOS_PROFILE`. `build-mac-app` writes `target/Alting.app`. Pass `--ios` to `build-mac-app` to keep the iOS XCFramework slices.

## Live UI inspection, driving, and benchmarking (`alting ui` + `alting bench`)

Never use external Screen Recording or GUI clicking tools on the user's desktop. `AltingMac` includes an isolated automation and perf server. The automation port is `ALTING_AUTOMATION_PORT`, and the default is `18088`. Pass `--data-dir` so the app does not write `~/Library/Application Support/Alting`.

```bash
# Launch isolated background instance (never steals focus or touches ~/Library/Application Support/Alting)
target/debug/alting ui launch --port 18088 --data-dir /tmp/alting-ui-dev

# Inspect state & layout geometry warnings
target/debug/alting ui --port 18088 state

# Drive UI deterministically
target/debug/alting ui --port 18088 act bootstrap --url http://127.0.0.1:18080 --username dev --password password123
target/debug/alting ui --port 18088 act select-channel general
target/debug/alting ui --port 18088 act open-sheet connect_bot
target/debug/alting ui --port 18088 act quick-search "deploy"

# Capture Retina PNG (dark/light, arbitrary size, compositing attached sheets) -> inspect with read_file!
target/debug/alting ui --port 18088 screenshot --out /tmp/alting-shot.png --appearance dark --width 1320 --height 840

# Seed realistic data + run frame-time/latency/memory benchmark
target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" bench seed --channels 6 --messages 600 --threads 25
target/debug/alting ui --port 18088 perf
```

The iOS app has the same automation API. It runs headless in the Simulator, which shares host loopback, so it never touches your desktop:

```bash
target/debug/alting ui --port 18089 launch --ios [--simulator "iPad Pro 13-inch (M5)"] --data-dir /tmp/alting-ios-dev
target/debug/alting ui --port 18089 act login --url http://127.0.0.1:18080 --username dev --password password123
target/debug/alting ui --port 18089 elements --interactive      # accessibility tree: label, identifier, traits, frame
target/debug/alting ui --port 18089 act tap "Send"              # or: act tap --identifier composer.channel
target/debug/alting ui --port 18089 act back                    # pop one level (sheet → prompt → edit → inspector → sidebar)
target/debug/alting ui --port 18089 act dynamic-type accessibility3
target/debug/alting ui --port 18089 screenshot --out /tmp/alting-ios.png --appearance dark   # logs: /tmp/alting-ui-18089.log
```

## Skills

- [verify-alting](.agents/skills/verify-alting/SKILL.md) — Full isolated verification runbook & feature map
- [create-verification-skill](.agents/skills/create-verification-skill/SKILL.md) — Generate verification skills for new apps/surfaces
- [maintain-verification-skill](.agents/skills/maintain-verification-skill/SKILL.md) — Audit verification assets against code drift

## Enforced rules

| Rule | Enforcement |
|------|-------------|
| Prefer `cargo … --locked` over `--offline` in agent-facing docs | `scripts/check-no-cargo-offline.sh` (CI) |
| Workspace version bumps go through `cargo run -p xtask -- bump-version …` | `xtask` `bump-version`; release tags must match via `scripts/check-release-tag.sh` |
| No narration comments in scanned `*.rs` / `*.swift` / `*.sh` / `bin/*` / `*.sql` (shell may keep only `#!`) | `cargo run -p xtask -- check-comments` (CI) |
