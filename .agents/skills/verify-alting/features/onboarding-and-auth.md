# Onboarding & Auth

Onboarding and authentication let a workspace owner initialize a fresh server, sign in or join via an invite code, and persist the active workspace connection in isolated app storage.

## Sub-features

- `onboarding-empty-state` presents the server onboarding sheet (`Sign In`, `Bootstrap`, `Join via Invite`) when no workspace is configured.
- `auth-bootstrap` creates the first owner account, connects to the server, and auto-creates `#general`.
- `auth-invite-register` issues an invite code and registers a second member account via CLI.
- `auth-login` authenticates an existing user via CLI or app sign-in.

## How to get to it (user POV)

- Launch `AltingMac` with an empty data directory so the onboarding sheet opens automatically over the empty workspace window.
- Click `+` (`⌘N`) in the left workspace rail to add another server using `Sign In`, `Bootstrap`, or `Join via Invite`.
- Run `alting bootstrap --url http://127.0.0.1:18080 --username dev` and enter the password at the prompt (no echo, then confirm). `alting login` and `alting register` do the same. `--password` still works and is saved in shell history. `--password-stdin` reads one line and skips confirmation. `--url` and `--token` work before or after the subcommand.
- In `alting tui`, an unclaimed server shows **Create owner** and, after a failed sign-in, "This server has no owner yet." `GET /health` reports `"bootstrapped": false` until the first owner exists.

## Driving it with alting ui

Preconditions:

- Fresh isolated stack started via `.agents/skills/verify-alting/scripts/verify-env.sh start --fresh`.
- Empty `--data-dir` (`/tmp/alting-verify-env/ui-data`) so `AltingMac` opens with no saved workspaces.
- Server is healthy at `http://127.0.0.1:18080` and UI automation is healthy at `http://127.0.0.1:18088`.

- **Inspect initial onboarding state.** Check UI state and capture the onboarding sheet before bootstrapping. Run `mkdir -p /tmp/alting-verify-artifacts/onboarding-and-auth`, `target/debug/alting ui --port 18088 state`, and `target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/onboarding-and-auth/onboarding-dark.png --appearance dark --width 1320 --height 840`. `open_sheets.onboarding` is `true`, `open_sheets.attached_sheet` is `true`, `active_workspace_id` is `null`, and `layout_warnings` is `[]`.
- **Bootstrap server owner.** Submit the bootstrap action through the desktop UI. Run `target/debug/alting ui --port 18088 act bootstrap --url http://127.0.0.1:18080 --username dev --password password123 --display-name "Verify Owner"`. The owner account is created and the onboarding sheet dismisses.
- **Confirm workspace connection.** Read back UI state and check saved server storage. Run `target/debug/alting ui --port 18088 state` and verify `/tmp/alting-verify-env/ui-data/servers.json` exists. `active_workspace_id` is non-null, `open_sheets.onboarding` is `false`, `connection_status` is `"connected"`, `selected_channel_name` is `"general"`, `layout_warnings` is `[]`, and `servers.json` exists only in `/tmp/alting-verify-env/ui-data/servers.json` (never in `~/Library/Application Support/Alting`).
- **Verify CLI auth and invite registration.** Query `/api/v1/auth/me`, create an invite code, and register plus sign in as `@alice` using an isolated CLI config file. Run:
  ```bash
  TOKEN=$(python3 -c 'import json; print(json.load(open("/tmp/alting-verify-env/ui-data/servers.json"))[0]["token"])')
  target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" me
  INVITE=$(target/debug/alting --url http://127.0.0.1:18080 --token "$TOKEN" invite create | python3 -c 'import json,sys; print(json.load(sys.stdin)["code"])')
  target/debug/alting --url http://127.0.0.1:18080 --config /tmp/alting-verify-env/member-cli.toml register --invite "$INVITE" --username alice --password password123 --display-name "Alice"
  target/debug/alting --url http://127.0.0.1:18080 --config /tmp/alting-verify-env/member-cli.toml login --username alice --password password123
  ```
  Each command exits `0`, `me` reports the owner account, `register` creates `@alice`, and `login` returns a valid session.
- **Proof.** Capture the connected post-bootstrap workspace alongside `onboarding-dark.png` and inspect both PNGs with `read_file`. Run `target/debug/alting ui --port 18088 screenshot --out /tmp/alting-verify-artifacts/onboarding-and-auth/connected-dark.png --appearance dark --width 1320 --height 840`. Both screenshots render cleanly without clipped form fields or buttons, and `alting ui --port 18088 state` confirms `"connection_status": "connected"` and `"layout_warnings": []`.

## Gotchas

- `POST /api/v1/auth/bootstrap` only succeeds once on a fresh SQLite database; subsequent runs must use `login` or `verify-env.sh start --fresh`. `GET /health` then reports `"bootstrapped": true` and nothing else about the accounts.
- `alting join` opens the TUI. It has no password flag. The password is typed in the sign-in modal.
- Always pass `--data-dir` to `alting ui launch` (and `--config` to `alting` during multi-user tests) to avoid polluting user config files.
