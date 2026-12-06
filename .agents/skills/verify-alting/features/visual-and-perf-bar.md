# Visual & Perf Bar

Visual and performance verification audits window layout geometry across supported sizes, verifies dark and light Retina rendering, and measures memory, channel-switch latency, scroll frame times, and concurrent server write throughput.

## Sub-features

- `layout-audit` verifies every visible control stays in bounds with zero-size or overflow warnings (`layout_warnings: []`) at standard (`1320x840`) and minimum (`960x620`) window sizes.
- `appearance-rendering` captures Retina PNGs in `dark` and `light` appearances, including composited attached sheets.
- `ui-perf-sweep` measures `rss_mb`, `channel_switch` latency, and a 50-step scroll sweep (`p50_frame_ms`, `p95_frame_ms`, `p99_frame_ms`, `frames_over_8_3ms`, `frames_over_16_7ms`).
- `server-burst-throughput` benchmarks concurrent message write throughput with `alting bench burst`.

## How to get to it (user POV)

- Resize the desktop window between standard (`1320x840`) and minimum (`960x620`) dimensions while toggling macOS Dark and Light appearances.
- Switch between populated channels and scroll through message timelines.
- Run `alting ui state`, `alting ui screenshot`, `alting ui perf`, and `alting bench burst` from a terminal.

## Driving it with alting ui

Preconditions:

- Isolated stack started and seeded with realistic load: `250` messages, `6` channels, `15` threads via `.agents/skills/verify-alting/scripts/verify-env.sh seed` (or heavy stress load via `ALTING_VERIFY_MESSAGES=600 ALTING_VERIFY_THREADS=25 .agents/skills/verify-alting/scripts/verify-env.sh seed`).
- `#general` is populated so the 50-step scroll sweep exercises real message rows.

- **Audit layout across standard and narrow window sizes.** Resize between `1320x840` and `960x620` and inspect `layout_warnings`. Run:
  ```bash
  target/debug/alting ui --port 18088 act resize 1320 840
  target/debug/alting ui --port 18088 state
  target/debug/alting ui --port 18088 act resize 960 620
  target/debug/alting ui --port 18088 state
  target/debug/alting ui --port 18088 act resize 1320 840
  ```
  `layout_warnings` is `[]` and `error_banner` is `null` at both `1320x840` and `960x620`.
- **Run UI performance sweep.** Execute the built-in performance sweep across active channels and timeline scroll. Run `target/debug/alting ui --port 18088 perf`. Reported metrics meet the perf bar: `rss_mb <= 250`, `channel_switch.p95_ms <= 50`, `scroll_sweep.p95_frame_ms <= 8.3` (120 Hz budget; must stay `<= 16.7` on 60 Hz / software display), and `scroll_sweep.frames_over_16_7ms == 0`.
- **Run CLI burst write throughput check.** Send 100 concurrent messages to `#random`. Run:
  ```bash
  TOKEN=$(python3 -c 'import json; print(json.load(open("/tmp/alting-verify-env/ui-data/servers.json"))[0]["token"])')
  target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" bench burst --channel random --count 100 --concurrency 8
  ```
  All 100 writes complete with `0` errors and low p95 server write latency.
- **Proof.** Capture dark and light `#general` screenshots and inspect both PNGs with `read_file`. Run:
  ```bash
  mkdir -p /tmp/alting-verify-artifacts/visual-and-perf-bar
  target/debug/alting ui --port 18088 act select-channel general
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/visual-and-perf-bar/general-dark.png --appearance dark --width 1320 --height 840
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/visual-and-perf-bar/general-light.png --appearance light --width 1320 --height 840
  ```
  Both PNGs confirm non-blank, crisp dark and light rendering with proper contrast, zero clipping, and `layout_warnings: []`.

## Gotchas

- `AltingMac` enforces a minimum window size of `960x620`; requesting smaller widths or heights clamps to minimum dimensions.
- `alting ui perf` restores the original selected channel and scroll position after the 50-step sweep, but ensure the active channel has plenty of messages (such as `#general` after `bench seed`) so the scroll sweep exercises real message rows.
- Concurrent `bench seed` and `bench burst --concurrency 8` writes rely on SQLite WAL mode with a single write pool; running the temp DB on a slow or network-mounted filesystem can inflate write latency.
