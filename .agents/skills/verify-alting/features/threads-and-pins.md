# Threads & Pins

Threads and pins let a user open a right-hand inspector drawer to read and reply inside a message thread, pin messages, review all pinned messages in a channel, and dismiss the inspector cleanly.

## Sub-features

- `thread-open-reply` opens the thread inspector for a root message and appends thread replies.
- `message-pin-toggle` pins a message in the current channel.
- `pins-inspector` opens the channel pins list in the inspector drawer.
- `inspector-close` closes the right-hand inspector drawer and clears the active thread selection.

## How to get to it (user POV)

- Click a `💬 N replies` pill on a message or click the thread button in a message's hover toolbar to open the thread inspector.
- Click the pin icon in a message's hover toolbar to pin or unpin that message.
- Click the pins button in the channel header to open the pins inspector.
- Click the close button (`✕`) in the inspector drawer header to hide it.

## Driving it with alting ui

Preconditions:

- Isolated stack started and seeded via `.agents/skills/verify-alting/scripts/verify-env.sh start --fresh && .agents/skills/verify-alting/scripts/verify-env.sh seed`.
- `#general` contains seeded threaded conversations (`reply_count >= 3`) and pinned messages.

- **Locate a threaded root message.** Select `#general` and pick a recent message with existing replies (falling back to the latest message). Run:
  ```bash
  target/debug/alting ui --port 18088 act select-channel general
  TOKEN=$(python3 -c 'import json; print(json.load(open("/tmp/alting-verify-env/ui-data/servers.json"))[0]["token"])')
  THREAD_ROOT=$(curl -fsS -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:18080/api/v1/channels/general/messages?limit=60" | python3 -c '
  import json, sys
  msgs = json.load(sys.stdin)["messages"]
  for m in msgs:
      if m.get("reply_count", 0) > 0:
          print(m["id"]); sys.exit(0)
  print(msgs[-1]["id"])
  ')
  ```
  `$THREAD_ROOT` resolves to a message ID in `#general`.
- **Open thread inspector and send a reply.** Open the thread drawer, post a thread reply, and check UI state. Run:
  ```bash
  target/debug/alting ui --port 18088 act open-thread "$THREAD_ROOT"
  target/debug/alting ui --port 18088 act send --body "Verification thread reply check" --thread "$THREAD_ROOT"
  target/debug/alting ui --port 18088 state
  ```
  `inspector_mode` is `"thread"`, `active_thread_root_id` equals `$THREAD_ROOT`, `thread_replies_count` increments, and `layout_warnings` is `[]`.
- **Pin message and open Pins inspector.** Pin `$THREAD_ROOT`, switch the inspector to pins mode, and verify state. Run:
  ```bash
  target/debug/alting ui --port 18088 act pin "$THREAD_ROOT"
  target/debug/alting ui --port 18088 act open-pins
  target/debug/alting ui --port 18088 state
  ```
  `inspector_mode` is `"pins"`, `pinned_count >= 1`, and `layout_warnings` is `[]`.
- **Close inspector drawer.** Dismiss the inspector and verify state resets. Run `target/debug/alting ui --port 18088 act close-inspector` and `target/debug/alting ui --port 18088 state`. `inspector_mode` returns to `"hidden"` and `active_thread_root_id` is `null`.
- **Proof.** Capture screenshots of both the thread inspector and pins inspector at `1360x840`, confirm `layout_warnings: []`, and inspect both PNGs with `read_file`. Run:
  ```bash
  mkdir -p /tmp/alting-verify-artifacts/threads-and-pins
  target/debug/alting ui --port 18088 act open-thread "$THREAD_ROOT"
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/threads-and-pins/thread-dark.png --appearance dark --width 1360 --height 840
  target/debug/alting ui --port 18088 act open-pins
  target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/threads-and-pins/pins-dark.png --appearance dark --width 1360 --height 840
  target/debug/alting ui --port 18088 act close-inspector
  ```
  Both PNGs confirm the 3-pane split (workspace rail, sidebar, timeline, and `320–440pt` inspector drawer) fits cleanly without overlapping text or clipped composers.

## Gotchas

- Target messages for `open-thread` or `pin` must be loaded in the active channel timeline, pinned list, or active thread; pick from `recent_message_ids` or the last 50 channel messages.
- Use `--width 1360` when capturing an open inspector drawer so the timeline and drawer (`320–440pt`) both have comfortable horizontal room; also verify `layout_warnings: []` at minimum window width (`960x620`).
