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

On first launch without a saved token, `alting tui` opens a built-in **Sign In / Create owner / Join with Invite** modal and saves credentials to `~/.config/alting/config.toml` (so subsequent runs only need `alting` or `alting tui`).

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

### Create the owner account

A new server has no owner. Create one from the CLI:

```bash
alting bootstrap --url http://127.0.0.1:8080 --username OWNER
```

The CLI asks for the password twice and does not echo it. `--url` works before or after the subcommand.

- `--password <PASSWORD>` still works, but the password lands in your shell history.
- Scripts can pass `--password-stdin` and write the password as the first line of stdin.

The TUI sign-in screen has a **Create owner** tab. If you sign in to a server that has no owner, the TUI shows `This server has no owner yet. Create one.` and switches to that tab.

The macOS and iOS connect sheets already have a bootstrap tab (**Bootstrap** on macOS, **New Server** on iOS). Signing in to a server that has no owner shows the same message and selects that tab.

Expose privately to your devices over Tailscale HTTPS with:

```bash
tailscale serve --bg 8080
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/MCP_PROTOCOL.md](docs/MCP_PROTOCOL.md) for protocol and deployment details (including S3 storage configuration and upload limits).
