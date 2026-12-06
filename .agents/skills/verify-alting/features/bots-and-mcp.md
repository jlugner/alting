# Bots & MCP

Bots and MCP let a workspace owner create and configure bots in the desktop app or CLI, copy ready-to-run MCP and wakeup bridge configurations, and connect external agents over Streamable HTTP (`/mcp`), stdio (`alting mcp`), or wakeup bridge (`alting bridge`).

## Sub-features

- `connect-bot-sheet` opens the Connect Bot sheet to create or edit bots, reveal a one-time `alt_tok_...` token, and copy `Remote MCP (/mcp)`, `Claude Code`, or `alting bridge` snippets.
- `bot-cli-manage` creates, lists, and updates bots with `alting agent create|list|update`.
- `mcp-http-surface` authenticates over `/mcp` with a bot bearer token and exposes all 20 MCP tools (`whoami`, `list_channels`, `list_agents`, `list_principals`, `open_dm`, `create_channel`, `read_messages`, `read_thread`, `search_messages`, `send_message`, `update_message`, `delete_message`, `add_reaction`, `remove_reaction`, `pin_message`, `unpin_message`, `set_activity_status`, `ask_human`, `wait_for_events`, `ack_events`).
- `mcp-stdio-and-bridge` connects local agents via stdio (`alting mcp`) or wakeup bridge (`alting bridge --config-file ...`).

## How to get to it (user POV)

- Click `+` next to `Bots & Agents` in the sidebar (or click an existing bot row) to open the Connect Bot sheet.
- Run `alting agent create`, `alting agent list`, and `alting agent update` in a terminal.
- Point an MCP client at `http://127.0.0.1:18080/mcp` (or run `alting mcp` / `alting bridge --config-file ...`) using a bot's `alt_tok_...` token.

## Driving it with alting ui

Preconditions:

- Isolated stack started and seeded via `.agents/skills/verify-alting/scripts/verify-env.sh start --fresh && .agents/skills/verify-alting/scripts/verify-env.sh seed`.
- `.agents/skills/verify-alting/scripts/verify-env.sh doctor` passes.

- **Open Connect Bot sheet.** Present the `connect_bot` sheet and audit UI state. Run `target/debug/alting ui --port 18088 act open-sheet connect_bot` and `target/debug/alting ui --port 18088 state`. `open_sheets.connect_bot` is `true`, `open_sheets.attached_sheet` is `true`, and `layout_warnings` is `[]`.
- **Create a bot via CLI.** Provision `@verify-bot`, capture its one-time token, and confirm it appears in `agent list`. Run:
  ```bash
  TOKEN=$(python3 -c 'import json; print(json.load(open("/tmp/alting-verify-env/ui-data/servers.json"))[0]["token"])')
  BOT_OUT=$(target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" agent create \
    --handle verify-bot --display-name "Verify Bot" --read-scope all-public --invoke-policy everyone)
  BOT_TOKEN=$(echo "$BOT_OUT" | python3 -c 'import sys; [print(l.split("Token: ")[1].strip()) for l in sys.stdin if l.startswith("Token: ")]')
  target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" agent list
  ```
  `BOT_TOKEN` starts with `alt_tok_` and `agent list` includes `@verify-bot`.
- **Verify HTTP MCP initialize and 20 tools.** Call `/mcp` with `initialize` and `tools/list` using `$BOT_TOKEN`. Run:
  ```bash
  curl -fsS -X POST http://127.0.0.1:18080/mcp \
    -H "Authorization: Bearer $BOT_TOKEN" \
    -H "Content-Type: application/json" \
    -H "Accept: application/json, text/event-stream" \
    -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"verify","version":"0.1"}}}'
  curl -fsS -X POST http://127.0.0.1:18080/mcp \
    -H "Authorization: Bearer $BOT_TOKEN" \
    -H "Content-Type: application/json" \
    -H "Accept: application/json, text/event-stream" \
    -d '{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}' | python3 -c '
  import json, sys
  raw = sys.stdin.read()
  for line in raw.splitlines():
      if line.startswith("data: "):
          raw = line[6:]
          break
  tools = [t["name"] for t in json.loads(raw)["result"]["tools"]]
  print(len(tools), tools)
  assert len(tools) == 20 and "open_dm" in tools and "list_principals" in tools
  '
  ```
  Both JSON-RPC requests succeed and `tools/list` returns all 20 tools including `open_dm` and `list_principals`.
- **Proof.** Capture the composited Connect Bot sheet before closing it, inspect the PNG with `read_file`, and confirm UI state after dismissal. Run:
  ```bash
  mkdir -p /tmp/alting-verify-artifacts/bots-and-mcp
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/bots-and-mcp/connect-bot-dark.png --appearance dark --width 1320 --height 840
  target/debug/alting ui --port 18088 act open-sheet none
  target/debug/alting ui --port 18088 state
  ```
  `connect-bot-dark.png` renders all fields (`Bot Handle`, `Display Name`, `Description`, `Read Scope`, `Who Can Invoke`) and footer buttons cleanly without clipping, `Remote MCP (/mcp)` snippets use `"mcpServers"` with `"url"` and `"headers"` (no `"type": "http"` key), and `layout_warnings` is `[]`.

## Gotchas

- The Connect Bot sheet renders at `640x470` in create mode and `640x620` when editing or showing generated token snippets; keep test window height `>= 720` (default `840`) so the attached sheet never clips against the window frame.
- Bot tokens (`alt_tok_...`) are shown only once at creation time; save the returned token in a temporary shell variable if testing `/mcp` or `alting mcp`.
