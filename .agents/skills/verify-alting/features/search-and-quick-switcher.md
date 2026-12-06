# Search & Quick Switcher

Search and the Quick Switcher let a user jump to channels by name or topic, search indexed message history across the workspace, and navigate results via keyboard or CLI.

## Sub-features

- `quick-switcher-open` presents the `560x420` Quick Switcher sheet from the keyboard shortcut or sidebar/header search controls.
- `channel-filter` filters workspace channels locally by display name and topic.
- `message-fts-search` searches full-text indexed messages after a 120ms debounce when the trimmed query is at least 2 characters.
- `keyboard-navigation` navigates hits with `Up`/`Down`, activates the `⏎`-highlighted selection with `Return`, and dismisses with `Escape`.
- `search-cli` queries full-text search from the terminal.

## How to get to it (user POV)

- Press `⌘K`, click the sidebar magnifying glass, or click the `⌘K` button in the channel header.
- Type a channel name or search term (`>= 2` characters for message hits), move selection with `Up`/`Down`, and press `Return` to navigate or `Escape` to dismiss.
- Run `alting search <query> --limit N` in a terminal.

## Driving it with alting ui

Preconditions:

- Isolated stack started and seeded via `.agents/skills/verify-alting/scripts/verify-env.sh start --fresh && .agents/skills/verify-alting/scripts/verify-env.sh seed`.
- Seeded channels contain full-text indexed messages matching `"SQLite"`, `"AltingMac"`, `"rollout"`, and `"patch"`.

- **Open Quick Switcher and search.** Run `quick-search "SQLite"`, wait for the 120ms debounce plus async RPC, and inspect UI state. Run:
  ```bash
  target/debug/alting ui --port 18088 act quick-search "SQLite"
  sleep 0.35
  target/debug/alting ui --port 18088 state
  ```
  `open_sheets.quick_switcher` is `true`, `open_sheets.attached_sheet` is `true`, and `layout_warnings` is `[]`.
- **Cross-check search via CLI.** Run the same query through the CLI against `/api/v1/search`. Run:
  ```bash
  TOKEN=$(python3 -c 'import json; print(json.load(open("/tmp/alting-verify-env/ui-data/servers.json"))[0]["token"])')
  target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" search "SQLite" --limit 10
  ```
  Exit code `0` and stdout return matching `"SQLite"` hits across seeded channels.
- **Dismiss Quick Switcher.** Close the sheet cleanly. Run `target/debug/alting ui --port 18088 act open-sheet none` and `target/debug/alting ui --port 18088 state`. `open_sheets.quick_switcher` is `false` and `open_sheets.attached_sheet` is `false`.
- **Proof.** Capture the populated Quick Switcher sheet before dismissing it and inspect the PNG with `read_file`. Run:
  ```bash
  mkdir -p /tmp/alting-verify-artifacts/search-and-quick-switcher
  target/debug/alting ui --port 18088 act quick-search "SQLite"
  sleep 0.35
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/search-and-quick-switcher/quick-switcher-dark.png --appearance dark --width 1320 --height 840
  target/debug/alting ui --port 18088 act open-sheet none
  ```
  The screenshot confirms the `560x420` Quick Switcher renders query `"SQLite"` and populated hit rows (`#channel`, `@author`, `BOT` badges, timestamps, message previews) rather than a loading indicator or `"No Matches"`.

## Gotchas

- Quick Switcher waits 120ms after query changes before dispatching the async search RPC; wait ~250–350ms (`sleep 0.35`) after `act quick-search` before taking a screenshot so results have landed in the UI.
- Queries shorter than 2 trimmed characters clear message hits and filter channels locally only.
