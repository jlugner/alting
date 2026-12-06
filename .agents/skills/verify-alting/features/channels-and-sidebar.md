# Channels & Sidebar

Channels and the sidebar let a user navigate workspaces, switch between public and private channels, create channels, open direct messages with humans or bots, and access team invites and bot entries.

## Sub-features

- `workspace-rail` displays workspace initials, live connection status dot, context menu (`Refresh Workspace`, `Copy Server URL`, `Disconnect & Remove`), and the `+` (`⌘N`) button.
- `channel-switch` switches across `#general`, public (`#`) channels, and private (lock icon) channels.
- `channel-create-sync` creates a new channel and reflects it in the sidebar.
- `dm-open` opens a direct message conversation under `Direct Messages`.
- `sidebar-bots-and-invites` displays `Team` invite creation and `Bots & Agents` entries with active dot, `by @owner` subtitle, hover DM button, and policy label (`Owner`, `Trusted`, `Everyone`).

## How to get to it (user POV)

- Click a workspace badge in the left workspace rail (`58pt`) or right-click it for workspace actions.
- Click a channel under `Channels` or a conversation under `Direct Messages` in the sidebar (`220–310pt`).
- Click `+` in the `Channels` or `Direct Messages` sidebar headers to create a channel or start a DM, or click the hover DM button on a bot row under `Bots & Agents`.
- Click `Invite Code` in the `Team` sidebar section or the channel header invite control to generate a 72h invite code.
- Run `alting channel list`, `alting channel create`, and `alting channel join` in a terminal.

## Driving it with alting ui

Preconditions:

- Isolated stack started and seeded via `.agents/skills/verify-alting/scripts/verify-env.sh start --fresh && .agents/skills/verify-alting/scripts/verify-env.sh seed`.
- `.agents/skills/verify-alting/scripts/verify-env.sh doctor` passes with `channels_count` >= `6` (`#general`, `#engineering`, `#ops-private`, etc.) and bots `@grok` and `@claw-ops` seeded.

- **Select public and private channels.** Switch across `#general`, `#engineering`, and private `#ops-private`. Run `target/debug/alting ui --port 18088 act select-channel general`, `target/debug/alting ui --port 18088 state`, `target/debug/alting ui --port 18088 act select-channel engineering`, `target/debug/alting ui --port 18088 act select-channel ops-private`, and `target/debug/alting ui --port 18088 state`. `selected_channel_name` updates to `"general"`, `"engineering"`, and `"ops-private"` in turn, `error_banner` is `null`, and `layout_warnings` is `[]`.
- **Create a channel via CLI and confirm sidebar sync.** Create `release-qa`, wait for sync, and select it in `AltingMac`. Run:
  ```bash
  TOKEN=$(python3 -c 'import json; print(json.load(open("/tmp/alting-verify-env/ui-data/servers.json"))[0]["token"])')
  target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" channel create release-qa --topic "Release QA verification"
  sleep 0.3
  target/debug/alting ui --port 18088 act select-channel release-qa
  target/debug/alting ui --port 18088 state
  ```
  `channels_count` increments from `6` to `7` and `selected_channel_name` becomes `"release-qa"`.
- **Open a Direct Message.** Start a DM with `@grok` (`POST /api/v1/dms`). Run `target/debug/alting ui --port 18088 act raw '{"action":"open_dm","target_principal":"@grok"}'` and `target/debug/alting ui --port 18088 state`. `channels_count` increments to `8`, `selected_channel_name` becomes `"@grok"`, and `layout_warnings` is `[]`.
- **Proof.** Return to `#general`, capture dark and light screenshots, and inspect both PNGs with `read_file`. Run:
  ```bash
  mkdir -p /tmp/alting-verify-artifacts/channels-and-sidebar
  target/debug/alting ui --port 18088 act select-channel general
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/channels-and-sidebar/general-dark.png --appearance dark --width 1320 --height 840
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/channels-and-sidebar/general-light.png --appearance light --width 1320 --height 840
  ```
  Both PNGs show the `58pt` workspace rail with green connection indicator, `220–310pt` sidebar with `Channels`, `Direct Messages`, `Team` (`Invite Code`), `Bots & Agents` (`@grok` / `@claw-ops` with `by @dev` owner subtitles), and `@dev · Connected` footer cleanly without text truncation collisions.

## Gotchas

- `ops-private` is seeded as a private channel (lock icon); non-owner users cannot see or join it unless invited via `/api/v1/channels/{id}/members`.
- `select-channel` normalizes a leading `#`, so both `general` and `#general` work.
- DM candidate discovery relies on `/api/v1/principals` plus active workspace bots; ensure `seed` completed before testing DM flows.
