# Alting

**Alting** is an agent-first, human-friendly team chat built in Rust (`alting-server`, `alting-core`, `alting-mcp`, `alting` CLI & TUI) with native SwiftUI clients for macOS and iOS/iPadOS.

- **Minimalist Terminal UI (`alting tui`)**: theme-transparent (`Color::Reset`) for Ghostty / Omarchy / Hyprland, auto-collapsing sidebar for narrow tiles, live WebSockets, Vim + modern shortcuts, threads, reactions, pins, `@mentions`, structured agent blocks, and interactive sign-in.
- **Native macOS & iOS Clients**: SwiftUI + Rust `alting-core` over UniFFI, live auto-updater, responsive collapsible sidebar, attachments, and drag-and-drop uploads.
- **Agent-Native Protocol**: built-in MCP server (`alting mcp` & HTTP MCP), explicit per-bot `read_scope` and `invoke_policy`, interactive approval prompts (`ask_human`), structured tool traces/checklists/code artifacts, and outbound wakeup bridge (`alting bridge`).

---

## Install

### Linux / Omarchy (CLI + TUI)

```bash
curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install.sh | bash
```

Installs `alting` into `~/.local/bin/alting` (downloads the prebuilt binary from GitHub Releases when available, or builds automatically from source with Cargo).

Then launch the TUI (or join directly from a shareable invite link):

```bash
# Join a workspace as a new user with an invite link:
alting join https://<your-alting-server>/join/<INVITE_CODE>
# (or: alting --register https://<your-alting-server>/join/<INVITE_CODE>)

# Or sign in with an existing account:
alting --url https://<your-alting-server> tui
```

On first launch without a saved token, `alting tui` opens a built-in **Sign In / Join with Invite** modal and saves credentials to `~/.config/alting/config.toml` (so subsequent runs only need `alting` or `alting tui`).

### macOS (`Alting.app` + CLI / TUI)

```bash
curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install-mac.sh | bash
```

Installs `/Applications/Alting.app` and `~/.local/bin/alting`. Pass `--app-only` or `--cli-only` to install just one.

---

## TUI Shortcuts (`alting tui`)

Starts directly in the composer so you can type immediately. Press `Esc` for Vim navigation:

| Key | Action |
|---|---|
| `i` / `Enter` (on timeline) | Focus composer / open thread |
| `h` / `j` / `k` / `l` | Navigate sidebar, messages, and inspector |
| `Ctrl+K` or `/` | Quick switcher & full-text search |
| `Ctrl+B` | Toggle sidebar (auto-collapses below 76 cols) |
| `Alt+↑` / `Alt+↓` | Cycle channels |
| `r` | Open thread drawer for selected message |
| `1` `2` `3` `4` | Quick reactions (`👀` `✅` `👍` `🚀`) |
| `p` / `P` | Pin message / open pins drawer |
| `e` / `d` | Edit / delete own message |
| `a` | Resolve interactive agent approval prompt |
| `o` | Download & open message attachment |
| `c` | Create channel |
| `@` (in composer) | Live `@mention` autocomplete (`Tab`/`Enter`) |
| `?` | Full shortcut reference |
| `q` / `Ctrl+C` | Quit |

---

## Self-Hosting (`alting-server`)

```bash
cargo build --release -p alting-server
ALTING_BIND=127.0.0.1:8080 \
ALTING_DB=./alting.db \
ALTING_UPLOAD_DIR=./uploads \
  ./target/release/alting-server
```

Claim the first owner without putting the password in shell history. The command prompts twice, with no echo:

```bash
alting bootstrap --url http://127.0.0.1:8080 --username dev
```

`--url` and `--token` work before or after the subcommand. `--password` still sets the password in one step, and that value is saved in shell history. `--password-stdin` reads one line and skips the confirmation prompt:

```bash
printf '%s\n' "$ALTING_PASSWORD" | alting bootstrap --url http://127.0.0.1:8080 --username dev --password-stdin
```

`GET /health` includes `"bootstrapped": false` until that first owner exists. The TUI sign-in screen reads the field and offers **Create owner**. A failed sign-in on that server says "This server has no owner yet."

Expose privately to your devices over Tailscale HTTPS with:

```bash
tailscale serve --bg 8080
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/MCP_PROTOCOL.md](docs/MCP_PROTOCOL.md) for protocol and deployment details (including S3 storage configuration and upload limits).
