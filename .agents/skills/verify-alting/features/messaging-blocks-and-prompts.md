# Messaging, Blocks & Prompts

Messaging, blocks, and prompts let users send rich Markdown messages with immediate optimistic display, group consecutive messages cleanly, toggle emoji reactions, and inspect or resolve structured agent cards (`ToolTrace`, `CodeArtifact`, `TaskChecklist`, `InteractivePrompt`, `AttachmentRef`).

## Sub-features

- `message-send-optimistic` inserts a sent Markdown message (`**bold**`, `` `code` ``, fenced blocks, blockquotes, `@mentions`) immediately and groups consecutive same-author messages within 240s under date separator pills (`Today`, `Yesterday`, `MMM d`).
- `composer-mention-autocomplete` opens a `@` teammate/bot suggestion popup immediately when `@` is typed in the channel or thread composer, filters live as characters are typed, and inserts `@<handle> ` on `Tab` / `Return` / click without shifting the message list.
- `message-hover-toolbar` overlays quick emoji reactions, reply, pin, and copy actions on hover without changing message row height or shifting sidebar bot rows.
- `message-react` toggles or adds clickable emoji reaction pills on a message.
- `blocks-render` displays expandable `ToolTrace` cards, `CodeArtifact` diffs/code blocks, `TaskChecklist` progress cards, and `AttachmentRef` blocks alongside `BOT`/`SYS` badges and `· by @owner` subtitles.
- `prompt-resolve` resolves a pending `InteractivePrompt` (`ApproveDeny` / `Buttons`) with an optional comment and renders the resolved summary state.

## How to get to it (user POV)

- Type in the bottom message composer in any channel or DM and press `Return` to send (`Shift+Return` inserts a newline).
- Type `@` in the channel or thread composer to bring up the filtered mention suggestions card; navigate with `Up`/`Down` and accept with `Tab`, `Return`, or click.
- Hover over a message row to add a quick reaction, reply, pin, or copy, or click an existing reaction pill below a message to toggle it.
- Open `#infra-gcp` or `#general` to inspect seeded structured blocks, expand `ToolTrace` steps, and click `Approve`, `Deny`, or option buttons on interactive prompts.

## Driving it with alting ui

Preconditions:

- Isolated stack started and seeded with `>= 250` messages via `.agents/skills/verify-alting/scripts/verify-env.sh start --fresh && .agents/skills/verify-alting/scripts/verify-env.sh seed`.
- Seeded channels contain `ToolTrace`, `CodeArtifact`, `TaskChecklist`, a pending `InteractivePrompt` in `#infra-gcp`, and a resolved `InteractivePrompt` in `#general`.

- **Send Markdown message and add reaction.** Select `#general`, send a formatted message, grab the newest ID from `recent_message_ids`, and add `"🚀"`. Run:
  ```bash
  target/debug/alting ui --port 18088 act select-channel general
  target/debug/alting ui --port 18088 act send --body "Verify **Markdown** and \`inline_code\` rendering."
  MSG_ID=$(target/debug/alting ui --port 18088 state | python3 -c 'import json,sys; print(json.load(sys.stdin)["recent_message_ids"][-1])')
  target/debug/alting ui --port 18088 act react --message "$MSG_ID" --emoji "🚀"
  target/debug/alting ui --port 18088 state
  ```
  The newly sent message appears immediately in `recent_message_ids`, renders formatted Markdown with the `"🚀"` reaction pill, and leaves `layout_warnings: []` and `error_banner: null`.
- **Verify message and reaction persistence.** Read back the latest messages in `#general` from the server API. Run:
  ```bash
  TOKEN=$(python3 -c 'import json; print(json.load(open("/tmp/alting-verify-env/ui-data/servers.json"))[0]["token"])')
  curl -fsS -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:18080/api/v1/channels/general/messages?limit=5"
  ```
  The response contains the persisted Markdown message and its `"🚀"` reaction.
- **Filter and accept `@mention` suggestions.** Select `#general`, set the composer text to `"@"`, verify `mention_suggestions` populates, narrow to `"Hey @gr"`, accept index `0`, and confirm the inserted handle. Run:
  ```bash
  target/debug/alting ui --port 18088 act select-channel general
  target/debug/alting ui --port 18088 act raw '{"action":"set_composer","text":"@"}'
  target/debug/alting ui --port 18088 state
  target/debug/alting ui --port 18088 act raw '{"action":"set_composer","text":"Hey @gr"}'
  target/debug/alting ui --port 18088 state
  target/debug/alting ui --port 18088 act raw '{"action":"accept_mention","index":0}'
  target/debug/alting ui --port 18088 state
  target/debug/alting ui --port 18088 act raw '{"action":"set_composer","text":""}'
  ```
  `mention_suggestions` populates at `"@"`, narrows to `["grok"]` at `"Hey @gr"`, and `accept_mention` produces `composer_text: "Hey @grok "` with `mention_suggestions: []` and `layout_warnings: []`.
- **Inspect non-growing message hover toolbar.** Trigger `hover_message` on a visible message ID, confirm `hovered_message_id` and `layout_warnings: []`, and clear hover afterward. Run:
  ```bash
  MSG_ID=$(target/debug/alting ui --port 18088 state | python3 -c 'import json,sys; print(json.load(sys.stdin)["recent_message_ids"][0])')
  target/debug/alting ui --port 18088 act raw "{\"action\":\"hover_message\",\"message_id\":\"$MSG_ID\"}"
  target/debug/alting ui --port 18088 state
  target/debug/alting ui --port 18088 act raw '{"action":"hover_message","message_id":null}'
  ```
  The floating reaction/reply/pin/copy toolbar overlays inside the message row with zero height shift (`layout_warnings: []`).
- **Inspect blocks and pending prompt.** Switch to `#infra-gcp` and capture the pending `InteractivePrompt` card before resolving it. Run:
  ```bash
  mkdir -p /tmp/alting-verify-artifacts/messaging-blocks-and-prompts
  target/debug/alting ui --port 18088 act select-channel infra-gcp
  target/debug/alting ui --port 18088 state
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/messaging-blocks-and-prompts/infra-prompts-dark.png --appearance dark --width 1320 --height 840
  ```
  `selected_channel_name` is `"infra-gcp"`, `layout_warnings` is `[]`, and the screenshot shows structured block cards and an unresolved interactive prompt.
- **Resolve the pending prompt.** Locate the unresolved `prompt_id` in `#infra-gcp` and resolve it with `"approve"` and a comment. Run:
  ```bash
  TOKEN=$(python3 -c 'import json; print(json.load(open("/tmp/alting-verify-env/ui-data/servers.json"))[0]["token"])')
  PROMPT_ID=$(curl -fsS -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:18080/api/v1/channels/infra-gcp/messages?limit=20" | python3 -c '
  import json, sys
  for m in json.load(sys.stdin)["messages"]:
      for b in m.get("blocks", []):
          if b.get("type") == "interactive_prompt" and not b.get("resolution"):
              print(b["prompt_id"])
              sys.exit(0)
  ')
  target/debug/alting ui --port 18088 act resolve-prompt --prompt-id "$PROMPT_ID" --option approve --comment "Approved in verification"
  ```
  The prompt transitions from pending to resolved state displaying `"Approved in verification"` with `error_banner: null`.
- **Proof.** Capture the post-resolution view in `#infra-gcp` and inspect both before/after PNGs with `read_file`. Run `target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/messaging-blocks-and-prompts/infra-resolved-dark.png --appearance dark --width 1320 --height 840` and `target/debug/alting ui --port 18088 state`. Both PNGs confirm `BOT` badges, `· by @owner` subtitles, timestamps, reaction pills, structured cards, and resolved prompt text render with readable spacing and zero clipping (`layout_warnings: []`).

## Gotchas

- `alting bench seed` only generates interactive prompts when `--messages >= 12`.
- Pressing `Return` in the message composer sends immediately; use `Shift+Return` to insert a newline.
- Consecutive messages from the same author within 240s group compactly only when the preceding message has no structured blocks or reactions.
