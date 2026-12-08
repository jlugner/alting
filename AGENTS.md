# Alting — Agent & Verification Guide

**Alting** is an agent-first, human-friendly team chat built in Rust (`alting-protocol`, `alting-mcp`, `alting-server`, `alting-core`, `alting` CLI) with native SwiftUI clients for macOS (`AltingMac`) and iOS/iPadOS (`AltingIOS`), both via `UniFFI` + `AltingKit`.

No code comments. `cargo run -p xtask -- check-comments` enforces it.

## Environment Paths (macOS)

- **Rust toolchain**: `$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/{cargo,rustc,rustdoc}` (or `cargo` on your `PATH`)
  - Pass `RUSTC="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin/rustc"` (and `RUSTDOC=...`) if `cargo` is not on your default `PATH`.
- **Xcode / SwiftPM**: `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`
  - Inside restricted sandboxes, pass `TMPDIR=/tmp CLANG_MODULE_CACHE_PATH=/tmp/clang-cache SWIFT_MODULECACHE_PATH=/tmp/swift-module-cache` and `--disable-sandbox` to `swift build`.

## Build & Test Commands

```bash
# 1. Check & test all Rust crates
cargo check --workspace --all-targets --locked
cargo test --workspace --locked

# 2. Build server + CLI binaries
cargo build -p alting-server -p alting --locked

# 3. Regenerate UniFFI XCFramework + Swift bindings
cargo run -p xtask --locked -- build-xcframework

# 4. Build & ad-hoc sign native target/Alting.app (add --ios to keep the iOS XCFramework slices)
cargo run -p xtask --locked -- build-mac-app

# 5. Build the iOS Simulator app target/AltingIOS.app (needs: rustup target add aarch64-apple-ios aarch64-apple-ios-sim)
cargo run -p xtask --locked -- build-ios-app

# 6. Signed build for a physical iPhone/iPad → target/AltingIOS-device.app (needs a provisioning profile for
#    dev.alting.ios: build any Xcode app with that bundle ID + automatic signing once; override with ALTING_IOS_PROFILE)
cargo run -p xtask --locked -- build-ios-app --device --release
xcrun devicectl device install app --device <udid> target/AltingIOS-device.app
```

## Live UI Inspection, Driving & Benchmarking (`alting ui` + `alting bench`)

Never use external Screen Recording or GUI clicking tools on the user's desktop. `AltingMac` includes an isolated automation & perf server:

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
