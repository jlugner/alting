# Alting verification map

This directory is the maintained source for verifying the user-facing behavior of Alting. Read the index before driving the app, then use the matching feature file as the recipe.

## Baseline preconditions

- Launch `alting-server` on `http://127.0.0.1:18080` and `AltingMac` automation on `http://127.0.0.1:18088` using `.agents/skills/verify-alting/scripts/verify-env.sh start --fresh`.
- Keep all disposable server and app state under `/tmp/alting-verify-env` (overrideable via `ALTING_VERIFY_DIR`).
- Seed the baseline workspace (`6` channels, `250` messages, `15` threads, `@grok` and `@claw-ops`) with `.agents/skills/verify-alting/scripts/verify-env.sh seed`, unless testing empty-state onboarding.
- Run `.agents/skills/verify-alting/scripts/verify-env.sh doctor` and confirm server `/health` is ok, `"connection_status": "connected"`, `"error_banner": null`, and `"layout_warnings": []`.
- Never connect to port `8080`, never touch `target/alting.db` or `~/Library/Application Support/Alting`, and never drive a live user instance not started by this verification run.

## Driving conventions

- Start every recipe from the baseline state unless its preconditions say otherwise.
- Drive desktop UI interactions through `target/debug/alting ui --port 18088 act ...` and inspect UI state with `target/debug/alting ui --port 18088 state` and `screenshot`.
- Treat every command, channel name, handle, and JSON payload as literal.
- Run terminal actions through `target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" ...` (and pass `--config` when testing a second user so local user configs remain untouched).
- Isolate or clean up test mutations across runs, and never remove proof artifacts during cleanup.

## Proof and skip reporting

- Save all proof artifacts under `/tmp/alting-verify-artifacts/<feature>/` (outside `/tmp/alting-verify-env/` so `verify-env.sh stop --clean` never deletes evidence).
- Capture the user action and the resulting state, not only the final screen.
- UI proof includes `alting ui --port 18088 state` (`"layout_warnings": []`, `"error_banner": null`) and Retina PNG screenshots inspected with `read_file` in the required appearances (`dark` / `light`).
- CLI and HTTP proof includes the exact command, stdout, and exit code (`0`).
- Mutation proof includes a read-only second view (`alting ui state`, `alting search`, `alting agent list`, or `/api/v1/...` GET readback) confirming the stored change.
- Record the feature ID, sub-feature ID, and entry point used alongside every artifact.
- Report an unreachable path with the attempted command and the unmet precondition.
- Do not report a skipped entry point as verified through a different path.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing the user-visible behavior. It then uses exactly four H2 sections in this order.

1. `Sub-features` lists short IDs with one line for each behavior.
2. `How to get to it (user POV)` lists every user entry point.
3. `Driving it with alting ui` starts with `Preconditions:` and uses labeled bullets that pair each user action with an exact command and observable result, ending with a `Proof.` bullet saving artifacts under `/tmp/alting-verify-artifacts/<feature>/`.
4. `Gotchas` lists traps that can waste or invalidate a verification run.

Keep implementation details out of the map. Name only user paths, stable handles, required state, commands, and observable proof.

## Features

- [Onboarding & Auth](./onboarding-and-auth.md) covers initial server bootstrap, sign-in, invite creation, and member registration across UI and CLI.
- [Channels & Sidebar](./channels-and-sidebar.md) covers workspace rail navigation, public/private channel switching, channel creation sync, direct messages, and sidebar bot/invite lists.
- [Messaging, Blocks & Prompts](./messaging-blocks-and-prompts.md) covers Markdown messaging, emoji reactions, structured blocks, and interactive prompt resolution.
- [Threads & Pins](./threads-and-pins.md) covers opening the thread inspector, replying in threads, pinning messages, viewing channel pins, and closing the inspector.
- [Bots & MCP](./bots-and-mcp.md) covers the Connect Bot sheet, bot CLI management, and authenticated HTTP/stdio MCP tool discovery.
- [Search & Quick Switcher](./search-and-quick-switcher.md) covers Quick Switcher channel filtering, full-text message search, keyboard navigation, and CLI search.
- [iOS Client](./ios-client.md) covers building and launching AltingIOS in the Simulator, iPhone/iPad navigation, composer mentions, message actions, sheets, accessibility-element tapping, Dynamic Type, and iOS perf.
- [Visual & Perf Bar](./visual-and-perf-bar.md) covers multi-size layout audits, dark/light Retina screenshots, memory/latency/scroll performance sweeps, and burst write throughput.
