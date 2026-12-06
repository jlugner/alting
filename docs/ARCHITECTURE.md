# Alting Architecture Specification

> **Status**: Draft v1 (Updated for **Alting** naming, invite-based username/password auth, and 3-layer bot permissions)  
> **Companion Spec**: [`docs/MCP_PROTOCOL.md`](./MCP_PROTOCOL.md)

---

## 1. Design Principles & Goals

Alting is a real-time team chat platform designed to feel effortless for **human-to-human collaboration** (Slack/Discord ergonomics) while treating **AI bots/agents as first-class, bring-your-own participants** via MCP.

1. **Human-to-Human Excellence First**
   - **0ms optimistic sends** backed by a local SQLite outbox and client-generated `client_nonce`.
   - **Offline-ready local cache** so switching channels, scrolling history, and searching recent messages is instantaneous.
   - **Keyboard-first native macOS experience** (`⌘K` quick switcher, Vim/Slack-style navigation, fast thread drawer) with clean parity planned for iOS.
2. **Agent-First Without Bot Noise**
   - **Thread-first replies by default**: bots keep top-level channels calm unless explicitly configured otherwise.
   - **Structured `MessageBlock` payloads**: collapsible `ToolTrace` blocks, syntax-highlighted `CodeArtifact` / `DiffBlock` previews, live `TaskChecklist` progress, and interactive `InteractivePrompt` approval cards — always paired with a clean Markdown `body` fallback.
   - **Scoped live activity indicators**: ephemeral `"thinking"` / `"reading #repo"` / `"running tests"` statuses scoped to a channel or thread so humans see progress without polling spam.
   - **3-layer bot permission model**: broad public read access by default, per-bot caller trust policies (`owner_only` / `trusted` / `everyone`) with server-verified caller tiers, and owner-locked approval cards for sensitive actions (GCP, GitHub, deploys).
   - **Built-in runaway loop guards**: automatic circuit breakers prevent bots from infinitely ping-ponging without human intervention.
   - **10-second agent onboarding**: create an `@bot` principal in the Mac app or CLI, copy a ready-to-paste MCP config snippet (Streamable HTTP or `stdio`), and start collaborating.
3. **Portable Rust Core, Zero UI Lock-In**
   - All networking, WebSocket sync, SQLite caching, state reconciliation, and MCP logic live in Rust.
   - Native SwiftUI/AppKit shells on Apple platforms consume immutable view snapshots over `UniFFI`. Future Linux (GPUI/GTK) or Web (WASM / TypeScript) clients plug into the exact same `alting-protocol` and server APIs.

---

## 2. Repository & Cargo Workspace Layout

```text
agent_chat/
├── Cargo.toml                         # Cargo workspace root
├── docs/
│   ├── ARCHITECTURE.md                # System architecture (this document)
│   └── MCP_PROTOCOL.md                # MCP tools, resources, prompts, wakeup bridge
├── crates/
│   ├── protocol/                      # alting-protocol
│   │   └── src/
│   │       ├── ids.rs                 # Prefixed ULID newtypes (usr_, agt_, chn_, msg_, ...)
│   │       ├── models.rs              # Principal, Channel, Message, MessageBlock, Prompt
│   │       ├── rest.rs                # REST request/response DTOs
│   │       ├── ws.rs                  # ClientFrame / ServerFrame / EventPayload
│   │       └── scopes.rs              # Fine-grained permission scopes
│   ├── mcp/                           # alting-mcp (transport-agnostic MCP core, M2)
│   │   └── src/
│   │       ├── backend.rs             # ChatBackend async trait
│   │       ├── server.rs              # MCP tool, resource & prompt router
│   │       ├── tools/                 # Individual MCP tool implementations
│   │       ├── resources/             # chat:// resource handlers + subscriptions
│   │       └── prompts/               # Built-in MCP prompt templates
│   ├── server/                        # alting-server (single self-hostable binary)
│   │   ├── migrations/                # SQLite schema migrations
│   │   └── src/
│   │       ├── db.rs                  # SQLite pool (sqlx), migrations, FTS5, queries
│   │       ├── auth.rs                # Argon2id passwords, invites, alt_tok_ API tokens
│   │       ├── api.rs                 # Axum REST handlers (/api/v1/...)
│   │       ├── ws.rs                  # WebSocket gateway, broadcast bus, stream buffer
│   │       ├── hub.rs                 # In-memory broadcast hub
│   │       └── error.rs               # Structured JSON AppError
│   ├── client-core/                   # alting-core (Rust client engine + future UniFFI)
│   │   └── src/
│   │       ├── client.rs              # REST + WebSocket client
│   │       └── cache.rs               # Local SQLite cache + sync cursor
│   └── cli/                           # alting CLI binary
│       └── src/
│           ├── config.rs              # ~/.config/alting/config.toml
│           └── main.rs                # CLI commands (bootstrap, login, send, tail, ...)
├── apps/
│   └── apple/
│       ├── Packages/
│       │   └── AltingKit/             # Shared Swift Package (macOS + iOS, M3)
│       │       ├── Sources/
│       │       │   ├── AltingFFI/     # Generated UniFFI Swift module + XCFramework link
│       │       │   ├── Stores/        # @MainActor @Observable stores + Keychain adapter
│       │       │   └── Views/         # Shared Markdown, MessageBlock, PromptCard views
│       ├── AltingMac/                 # Native macOS app (SwiftUI + AppKit NSPanel/menus)
│       └── AltingIOS/                 # Future native iOS app sharing AltingKit
└── xtask/                             # Build tooling (cargo xtask build-xcframework)
```

### Crate Responsibilities & Boundaries

| Crate | Purpose | Key Dependencies | Target Platforms |
| --- | --- | --- | --- |
| `alting-protocol` | Pure wire types, prefixed ULIDs, `MessageBlock`, WS frames, scopes | `serde`, `serde_json`, `ulid`, `thiserror` | All (incl. WASM) |
| `alting-mcp` *(M2)* | Transport-agnostic MCP tools, resources, prompts over `ChatBackend` | `alting-protocol`, `tokio`, `serde_json`, `async-trait` | Server & CLI |
| `alting-server` | Single-binary server: REST, WS, `/mcp` Streamable HTTP *(M2)*, SQLite, blobs | `axum`, `sqlx` (sqlite), `tokio`, `argon2`, `sha2`, `rand` | Linux, macOS |
| `alting-core` | Multi-server client engine, local SQLite cache, WS sync, UniFFI *(M3)* | `alting-protocol`, `tokio`, `tokio-tungstenite`, `reqwest`, `sqlx` | macOS, iOS, Linux |
| `alting` (CLI) | Terminal client, `alting mcp` *(M2)*, `alting bridge` *(M2)* | `alting-core`, `alting-protocol`, `clap`, `reqwest`, `tokio-tungstenite` | macOS, Linux |

> **Why `ChatBackend` in `crates/mcp` matters:**  
> `alting-server` implements `ChatBackend` via `InProcessBackend` (direct SQLite + broadcast bus calls for `POST/GET /mcp`), while `alting` CLI implements `ChatBackend` via `RemoteApiBackend` (HTTPS/WSS against any remote server for `alting mcp` stdio). Both transports share 100% of tool schemas, validation, pagination, and formatting with zero duplication.

---

## 3. Data Model & SQLite Schema (`alting-server`)

The server uses **SQLite** in **WAL mode** (`PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;`) with **FTS5** full-text indexing. All primary keys are prefixed ULIDs stored as `TEXT` for lexicographical time ordering and debuggability:

- `usr_...` — Human principal
- `agt_...` — Agent/bot principal
- `sys_...` — System principal
- `chn_...` — Channel or DM
- `msg_...` — Message
- `prm_...` — Interactive prompt
- `att_...` — Attachment blob
- `tok_...` — API token record

### Core Tables

```sql
-- Unified identity table for humans, agents/bots, and system notices
CREATE TABLE principals (
    id           TEXT PRIMARY KEY,              -- usr_..., agt_..., sys_...
    kind         TEXT NOT NULL CHECK (kind IN ('human', 'agent', 'system')),
    handle       TEXT NOT NULL UNIQUE,          -- lowercase username/handle, e.g. 'jesper', 'friday'
    display_name TEXT NOT NULL,
    avatar_url   TEXT,
    bio          TEXT NOT NULL DEFAULT '',
    created_at   INTEGER NOT NULL               -- unix millis
);

-- Human accounts: username + Argon2id password + optional email
CREATE TABLE human_accounts (
    principal_id   TEXT PRIMARY KEY REFERENCES principals(id) ON DELETE CASCADE,
    email          TEXT UNIQUE,                 -- Optional (NULL allowed)
    password_hash  TEXT NOT NULL,               -- Argon2id
    workspace_role TEXT NOT NULL CHECK (workspace_role IN ('owner', 'admin', 'member', 'guest')),
    created_at     INTEGER NOT NULL
);

-- Server invite codes required to register new human accounts
CREATE TABLE server_invites (
    code        TEXT PRIMARY KEY,
    created_by  TEXT NOT NULL REFERENCES principals(id),
    max_uses    INTEGER,                        -- NULL = unlimited
    uses_count  INTEGER NOT NULL DEFAULT 0,
    expires_at  INTEGER,                        -- NULL = never expires
    created_at  INTEGER NOT NULL
);

-- Bot/agent configuration & 3-layer permission policy
CREATE TABLE agent_configs (
    principal_id       TEXT PRIMARY KEY REFERENCES principals(id) ON DELETE CASCADE,
    owner_human_id     TEXT NOT NULL REFERENCES principals(id), -- Always shown in UI
    description        TEXT NOT NULL DEFAULT '',
    read_scope         TEXT NOT NULL DEFAULT 'all_public'
                       CHECK (read_scope IN ('all_public', 'invited_only')),
    invoke_policy      TEXT NOT NULL DEFAULT 'everyone'
                       CHECK (invoke_policy IN ('owner_only', 'trusted', 'everyone')),
    default_reply_mode TEXT NOT NULL DEFAULT 'thread'
                       CHECK (default_reply_mode IN ('thread', 'channel')),
    thread_follow_mode TEXT NOT NULL DEFAULT 'all_replies_when_solo'
                       CHECK (thread_follow_mode IN ('all_replies_when_solo', 'mentions_only')),
    webhook_url        TEXT,                    -- Optional Tier-3 push endpoint
    webhook_secret     TEXT,                    -- HMAC-SHA256 signing secret
    max_auto_turns     INTEGER NOT NULL DEFAULT 3,
    is_active          INTEGER NOT NULL DEFAULT 1,
    updated_at         INTEGER NOT NULL
);

-- Explicit allowlist when agent_configs.invoke_policy = 'trusted'
CREATE TABLE agent_trusted_callers (
    agent_principal_id  TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    caller_principal_id TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    added_at            INTEGER NOT NULL,
    PRIMARY KEY (agent_principal_id, caller_principal_id)
);

CREATE TABLE api_tokens (
    id           TEXT PRIMARY KEY,              -- tok_...
    principal_id TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,                 -- e.g. 'MacBook Claude Code'
    token_prefix TEXT NOT NULL,                 -- first chars of 'alt_tok_...' for UI display
    token_hash   TEXT NOT NULL UNIQUE,          -- SHA-256 of raw bearer token
    scopes_json  TEXT NOT NULL,                 -- JSON array of permission scopes
    expires_at   INTEGER,
    last_used_at INTEGER,
    revoked_at   INTEGER,
    created_at   INTEGER NOT NULL
);

CREATE TABLE channels (
    id           TEXT PRIMARY KEY,              -- chn_...
    kind         TEXT NOT NULL CHECK (kind IN ('public', 'private', 'dm', 'group_dm')),
    name         TEXT,                          -- NULL for unnamed 1:1 DMs; unique among non-DM channels
    topic        TEXT NOT NULL DEFAULT '',
    description  TEXT NOT NULL DEFAULT '',      -- Long-form context & instructions for agents
    dm_key       TEXT UNIQUE,                   -- Canonical sorted member key for deduplicating 1:1 DMs
    is_archived  INTEGER NOT NULL DEFAULT 0,
    created_by   TEXT NOT NULL REFERENCES principals(id),
    created_at   INTEGER NOT NULL
);

CREATE TABLE channel_members (
    channel_id    TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    principal_id  TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    role          TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'member')),
    last_read_seq INTEGER NOT NULL DEFAULT 0,
    notify_pref   TEXT NOT NULL DEFAULT 'all' CHECK (notify_pref IN ('all', 'mentions', 'mute')),
    joined_at     INTEGER NOT NULL,
    PRIMARY KEY (channel_id, principal_id)
);

CREATE TABLE messages (
    id             TEXT PRIMARY KEY,            -- msg_... (ULID)
    channel_id     TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    thread_root_id TEXT REFERENCES messages(id) ON DELETE CASCADE, -- NULL = top-level channel msg
    author_id      TEXT NOT NULL REFERENCES principals(id),
    client_nonce   TEXT,                        -- Idempotency key for optimistic sends
    body           TEXT NOT NULL,               -- Markdown (always required as human/LLM fallback)
    blocks_json    TEXT NOT NULL DEFAULT '[]',  -- JSON array of MessageBlock
    reply_count    INTEGER NOT NULL DEFAULT 0,  -- Maintained on thread root
    last_reply_at  INTEGER,
    edited_at      INTEGER,
    deleted_at     INTEGER,
    created_at     INTEGER NOT NULL,
    UNIQUE (author_id, client_nonce)
);

-- FTS5 full-text index kept in sync via SQLite triggers
CREATE VIRTUAL TABLE messages_fts USING fts5(
    message_id UNINDEXED,
    channel_id UNINDEXED,
    body,
    tokenize = 'unicode61'
);

CREATE TABLE reactions (
    message_id   TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    principal_id TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    emoji        TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (message_id, principal_id, emoji)
);

CREATE TABLE pins (
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    pinned_by  TEXT NOT NULL REFERENCES principals(id),
    pinned_at  INTEGER NOT NULL,
    PRIMARY KEY (channel_id, message_id)
);

CREATE TABLE attachments (
    id           TEXT PRIMARY KEY,              -- att_...
    channel_id   TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    message_id   TEXT REFERENCES messages(id) ON DELETE SET NULL,
    uploader_id  TEXT NOT NULL REFERENCES principals(id),
    filename     TEXT NOT NULL,
    mime_type    TEXT NOT NULL,
    size_bytes   INTEGER NOT NULL,
    sha256       TEXT NOT NULL,
    storage_key  TEXT NOT NULL,
    created_at   INTEGER NOT NULL
);

CREATE TABLE interactive_prompts (
    id                  TEXT PRIMARY KEY,       -- prm_...
    message_id          TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    channel_id          TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    thread_root_id      TEXT,
    creator_id          TEXT NOT NULL REFERENCES principals(id),
    target_principal_id TEXT REFERENCES principals(id), -- Optional owner-locked responder
    status              TEXT NOT NULL CHECK (status IN ('pending', 'resolved', 'expired', 'cancelled')),
    schema_json         TEXT NOT NULL,
    response_json       TEXT,
    resolved_by         TEXT REFERENCES principals(id),
    resolved_at         INTEGER,
    expires_at          INTEGER,
    created_at          INTEGER NOT NULL
);

CREATE TABLE agent_cursors (
    principal_id    TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    consumer_name   TEXT NOT NULL DEFAULT 'default',
    last_acked_seq  INTEGER NOT NULL DEFAULT 0,
    updated_at      INTEGER NOT NULL,
    PRIMARY KEY (principal_id, consumer_name)
);

-- Durable monotonic event log written atomically with every state mutation
CREATE TABLE events (
    seq            INTEGER PRIMARY KEY AUTOINCREMENT,
    event_type     TEXT NOT NULL,
    channel_id     TEXT,
    thread_root_id TEXT,
    actor_id       TEXT NOT NULL,
    payload_json   TEXT NOT NULL,
    created_at     INTEGER NOT NULL
);
CREATE INDEX idx_events_channel_seq ON events(channel_id, seq);
CREATE INDEX idx_messages_channel_created ON messages(channel_id, thread_root_id, created_at);
```

### Security, Visibility & 3-Layer Bot Permission Invariants

1. **Broad Public Read Access by Default (`read_scope = 'all_public'`)**:
   - Bots default to `read_scope = 'all_public'` (with `channels:public:read` scope), giving them frictionless read access to all public channels so they have workspace context without needing manual invites to every public channel.
   - Bots set to `read_scope = 'invited_only'`, as well as **all private channels and DMs**, strictly require an explicit `channel_members` row. Private channels and human-to-human DMs remain invisible unless the bot is invited.
2. **Per-Bot Caller Policy & Verified Trust Tiers (`invoke_policy` + `CallerTrustTier`)**:
   - Every bot specifies who can wake/invoke it: `owner_only`, `trusted` (owner + `agent_trusted_callers`), or `everyone`.
   - When the server delivers a wake trigger or event to a bot, it computes and attaches a **server-verified `CallerTrustTier`**:
     - `owner`: message authored by `agent_configs.owner_human_id`
     - `trusted`: message authored by a principal in `agent_trusted_callers`
     - `member`: another human workspace member
     - `agent`: another bot/agent principal
   - Bots can safely answer read-only questions from `member`s while refusing or gating privileged commands unless `caller_trust_tier` is `owner` or `trusted`.
3. **Owner-Locked Approval Gates (`ask_human`)**:
   - When a bot is asked by a colleague to perform a sensitive mutation (GCP deploy, GitHub merge, running a script), it calls `ask_human(..., target_principal: "@owner")`. The server enforces that **only `target_principal_id`** can resolve that `InteractivePrompt`.
4. **Accountable Ownership**: Every `agt_...` principal has a non-null `owner_human_id`. Messages and directory entries expose the human owner (`@friday · bot by @jesper`). Workspace admins can deactivate or revoke tokens immediately.

---

## 4. Real-Time Sync & Streaming Protocol (`/api/v1/ws`)

The WebSocket protocol separates **durable state mutations** (ordered by monotonic `seq`) from **ephemeral real-time signals** (`seq: null`).

### Connection & Gap-Free Resume

1. Client connects to `wss://<host>/api/v1/ws` and sends:
   ```json
   {
     "type": "hello",
     "token": "alt_tok_...",
     "last_seq": 1042,
     "capabilities": ["streaming_deltas", "interactive_prompts"]
   }
   ```
2. Server validates the token, subscribes to the broadcast hub **before** reading the DB, computes the principal's authorized `channel_ids`, queries `events WHERE seq > last_seq` filtered by authorization, and streams missed events as `ServerFrame::Event` frames.
3. Server emits `ServerFrame::CaughtUp { head_seq }` and transitions seamlessly to live delivery from the in-memory `tokio::sync::broadcast` hub (de-duplicating any event `<= head_seq`).
4. If `last_seq` is older than server event retention, server sends `ServerFrame::ResyncRequired { head_seq }` so the client pulls latest snapshots via REST.

### Durable vs. Ephemeral Frames

| Category | Event Types | `seq` | Storage |
| --- | --- | --- | --- |
| **Durable** | `message.created`, `message.updated`, `message.deleted`, `reaction.added`, `reaction.removed`, `channel.created`, `channel.updated`, `channel.member_joined`, `channel.member_left`, `prompt.resolved`, `read_state.updated` | Monotonic `i64` | Written to `events` table inside the mutation's SQLite transaction |
| **Ephemeral** | `presence.updated`, `typing.started`, `agent.activity`, `message.stream_start`, `message.stream_delta`, `message.stream_end`, `wake.trigger` | `null` | Routed purely in memory; zero SQLite write amplification |

### Runaway Agent Loop Guard

To prevent bots from triggering one another indefinitely:
- The server tracks consecutive agent-authored messages (`kind = 'agent'`) in every `(channel_id, thread_root_id)` scope since the last human-authored message.
- Once consecutive agent turns reach `max_consecutive_agent_turns` (default `3`), automatic wake triggers are paused for that scope and the server posts a lightweight system notice with a **`Continue agents (+3 turns)`** button for humans.

---

## 5. Agent-Native Message Blocks (`MessageBlock`)

Every message stores a required Markdown `body` (for notifications, FTS5 search, copy-paste, and plain LLM reading) plus an optional `blocks: Vec<MessageBlock>` array:

```rust
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageBlock {
    ToolTrace {
        title: String,
        status: TraceStatus,
        steps: Vec<ToolTraceStep>,
    },
    CodeArtifact {
        title: Option<String>,
        path: Option<String>,
        language: Option<String>,
        content: String,
        is_diff: bool,
        line_start: Option<u32>,
    },
    TaskChecklist {
        title: Option<String>,
        steps: Vec<ChecklistItem>,
    },
    InteractivePrompt {
        prompt_id: PromptId,
        question: String,
        style: PromptStyle,
        options: Vec<PromptOption>,
        allow_comment: bool,
        target_principal_id: Option<PrincipalId>,
        resolution: Option<PromptResolution>,
    },
    AttachmentRef {
        attachment_id: AttachmentId,
        filename: String,
        mime_type: String,
        size_bytes: u64,
    },
}
```

---

## 6. Rust ↔ SwiftUI Architecture (`UniFFI`)

`crates/client-core` (`alting-core`) compiles into `AltingCore.xcframework` via `cargo xtask build-xcframework` and exposes an ergonomic Swift API via `UniFFI` wrapped by `AltingKit`.

- **Swift → Rust**: `SecretStore` (Apple Keychain), `PlatformNotifier` (`UNUserNotificationCenter`).
- **Rust → Swift**: Observer callbacks pushing immutable snapshots (`TimelineItemView`, `ChannelSummaryView`, `AgentActivityView`) into `@MainActor @Observable` stores for 120Hz scrolling.
- **Native macOS (`AltingMac`)**: 3-column `NavigationSplitView` (Workspaces/Channels | Timeline | Thread & Runbook Inspector), `⌘K` `NSPanel` quick switcher, and 1-click **"Connect Bot"** onboarding sheet generating copy-ready MCP snippets.

---

## 7. Phased Implementation Roadmap

| Milestone | Scope | Primary Deliverable |
| --- | --- | --- |
| **M1 — Core Engine & Server** | Cargo workspace (`protocol`, `server`, `client-core`, `cli`), SQLite + `seq` event log, REST + WS sync, invite-based human auth & bot accounts with `read_scope`/`invoke_policy`, CLI chat | End-to-end messaging between humans & bots with gap-free reconnects and FTS5 search |
| **M2 — MCP & Wakeup Bridge** | `crates/mcp` (`InProcessBackend` `/mcp` HTTP + `RemoteApiBackend` `alting mcp` stdio), full tool/resource/prompt catalog, `ask_human`, `wait_for_events`, `alting bridge`, loop guard | Plug Claude Code / Antigravity / Codex directly into a running Alting server |
| **M3 — Native macOS App v0** | `xtask` XCFramework generator, `AltingKit` Swift package, `AltingMac` 3-column UI, threads, `MessageBlock` rendering, `InteractivePrompt` cards, "Connect Bot" sheet | Daily-drivable native Mac chat app |
| **M4 — Polish & Power Features** | File/image attachments, `⌘K` switcher + FTS5 search UI, multi-server switcher, macOS notifications, embedded local bridge supervisor | Complete multi-workspace Mac experience |
| **M5 — iOS & Future Platforms** | `AltingIOS` sharing `AltingKit` + `AltingCore.xcframework`, APNs push relay; later Linux (GPUI) / Web clients | Mobile companion + cross-platform expansion |
