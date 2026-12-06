# iOS Client (AltingIOS)

`AltingIOS` is the native SwiftUI iPhone/iPad client. On iPhone it is one navigation stack (sidebar → channel → thread or pins); on iPad it is a split view with a trailing inspector column. It has the same automation server as `AltingMac` (`/ui/health`, `/ui/state`, `/ui/act`, `/ui/screenshot`, `/ui/perf`) plus `/ui/elements`, reachable from the host because the Simulator shares host loopback.

## Sub-features

- `ios-launch`: build the Simulator app and launch it headless with an automation port and isolated data dir.
- `ios-nav`: iPhone push/pop between sidebar, channel, and thread/pins; `back` steps out one level at a time.
- `ios-compose`: channel and thread composers, @mention suggestions, attachments (Photos, Files, Paste).
- `ios-messages`: long-press menu actions — reactions + picker, reply in thread, pin, inline edit, delete confirmation.
- `ios-sheets`: onboarding, quick switcher, connect bot / inspect bot, profile, create channel, new DM, channel invite, workspaces (settings).
- `ios-a11y`: accessibility tree listing and tapping by label/identifier; Dynamic Type up to `accessibility5`.
- `ios-ipad`: split view, inspector column, unread badges.

## How to get to it (user POV)

- Sidebar row tap opens a channel; long-press a message for its menu; thread pill opens the thread.
- Toolbar: search (quick switcher), compose menu (channel / DM / bot), pin button (pins), ••• (invite, search, copy ID, refresh).
- Profile footer gear opens Settings (servers, add/remove, about).
- Hardware keyboard: ⌘N add server, ⌘K quick switcher, ⇧⌘B connect bot, ⇧⌘P pins, ⌥↑/⌥↓ cycle channels, ⌘R refresh.

## Driving it with alting ui

Preconditions: `alting-server` on `:18080` seeded via `verify-env.sh start --fresh && verify-env.sh seed`; Xcode with an iOS Simulator runtime; `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`.

- **Build.** `cargo run -p xtask --offline -- build-ios-app` → `target/AltingIOS.app` (also regenerates the XCFramework with iOS slices).
- **Launch (iPhone).** `target/debug/alting ui --port 18089 launch --ios --data-dir /tmp/alting-verify-env/ios-data` → boots the newest iPhone Simulator headless, installs, launches, waits for `/ui/health`. App stdout/stderr go to `/tmp/alting-ui-18089.log`.
- **Launch (iPad).** `target/debug/alting ui --port 18090 launch --ios --simulator "iPad Pro 13-inch (M5)" --data-dir /tmp/alting-verify-env/ipad-data` → `state.horizontal_size_class == "regular"`.
- **Sign in.** `target/debug/alting ui --port 18089 act login --url http://127.0.0.1:18080 --username dev --password password123` → `workspaces_count: 1`, `welcome_screen: false`.
- **Navigate.** `act select-channel engineering` → `compact_path: ["channel"]`; `act open-thread <id>` → `["channel","inspector"]`, `inspector_mode: "thread"`; `act back` → one level up (sheet → delete prompt → edit → inspector → sidebar).
- **Compose.** `act raw '{"action":"set_composer","target":"thread","text":"hi @gr"}'` → `thread_mention_suggestions: ["grok"]`; `act tap "Mention @grok"`; `act tap Send` → `thread_replies_count` +1.
- **Messages.** `act react --message <id> --emoji 🎉`; `act raw '{"action":"open_sheet","sheet":"reaction_picker","message_id":"<id>"}'`; `act raw '{"action":"start_edit","message_id":"<id>"}'` → `editing_message_id`; `act raw '{"action":"request_delete","message_id":"<id>"}'` → `pending_delete_message_id` + confirmation dialog.
- **Sheets.** `act open-sheet <quick_switcher|connect_bot|profile|create_channel|new_dm|channel_invite|workspaces|none>` → `presented_sheet`.
- **Accessibility.** `target/debug/alting ui --port 18089 elements --interactive` lists label/identifier/traits/frame; `act tap <label>` or `act tap --identifier composer.channel`; `act dynamic-type accessibility3` (reset with `system`).
- **Perf.** `target/debug/alting ui --port 18089 perf` → opens the channel page first, then reports `channel_switch`, `scroll_sweep`, `rss_mb`, and `footprint_mb` (use `footprint_mb` on iOS; Simulator RSS includes shared runtime pages).
- **Proof.** `target/debug/alting ui --port 18089 screenshot --out /tmp/alting-verify-artifacts/ios/<name>.png --appearance dark` plus `state` JSON saved alongside; inspect every PNG.

## Gotchas

- Screenshots are the app's own windows at device size (`--width/--height` are ignored). The software keyboard is out-of-process and is not drawn; check `state.keyboard_visible`, or use `xcrun simctl io <udid> screenshot` for a full-device capture.
- The area behind a presented sheet is black on iPhone. iOS does this itself; it is not a rendering bug.
- `select-channel` waits up to 5 s for channels right after launch; other actions do not. Check `connection_status` first.
- `resize`, `check_updates`, and the `shortcuts`/`updater` sheets return HTTP 501 on iOS.
- `xcrun simctl launch --stdout/--stderr` does not capture output on current runtimes; the CLI passes `--log-file` to the app instead.
- Layout warnings flag interactive accessibility elements under 24 pt; text inputs are excluded (their tap area is the field chrome).
