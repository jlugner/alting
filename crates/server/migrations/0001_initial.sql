-- Initial Alting SQLite schema (WAL + FTS5 + monotonic event log)

CREATE TABLE IF NOT EXISTS principals (
    id           TEXT PRIMARY KEY,
    kind         TEXT NOT NULL CHECK (kind IN ('human', 'agent', 'system')),
    handle       TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    avatar_url   TEXT,
    bio          TEXT NOT NULL DEFAULT '',
    created_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS human_accounts (
    principal_id   TEXT PRIMARY KEY REFERENCES principals(id) ON DELETE CASCADE,
    email          TEXT UNIQUE,
    password_hash  TEXT NOT NULL,
    workspace_role TEXT NOT NULL CHECK (workspace_role IN ('owner', 'admin', 'member', 'guest')),
    created_at     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS server_invites (
    code        TEXT PRIMARY KEY,
    created_by  TEXT NOT NULL REFERENCES principals(id),
    max_uses    INTEGER,
    uses_count  INTEGER NOT NULL DEFAULT 0,
    expires_at  INTEGER,
    created_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_configs (
    principal_id       TEXT PRIMARY KEY REFERENCES principals(id) ON DELETE CASCADE,
    owner_human_id     TEXT NOT NULL REFERENCES principals(id),
    description        TEXT NOT NULL DEFAULT '',
    read_scope         TEXT NOT NULL DEFAULT 'all_public'
                       CHECK (read_scope IN ('all_public', 'invited_only')),
    invoke_policy      TEXT NOT NULL DEFAULT 'everyone'
                       CHECK (invoke_policy IN ('owner_only', 'trusted', 'everyone')),
    default_reply_mode TEXT NOT NULL DEFAULT 'thread'
                       CHECK (default_reply_mode IN ('thread', 'channel')),
    thread_follow_mode TEXT NOT NULL DEFAULT 'all_replies_when_solo'
                       CHECK (thread_follow_mode IN ('all_replies_when_solo', 'mentions_only')),
    webhook_url        TEXT,
    webhook_secret     TEXT,
    max_auto_turns     INTEGER NOT NULL DEFAULT 3,
    is_active          INTEGER NOT NULL DEFAULT 1,
    updated_at         INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_trusted_callers (
    agent_principal_id  TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    caller_principal_id TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    added_at            INTEGER NOT NULL,
    PRIMARY KEY (agent_principal_id, caller_principal_id)
);

CREATE TABLE IF NOT EXISTS api_tokens (
    id           TEXT PRIMARY KEY,
    principal_id TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    token_prefix TEXT NOT NULL,
    token_hash   TEXT NOT NULL UNIQUE,
    scopes_json  TEXT NOT NULL,
    expires_at   INTEGER,
    last_used_at INTEGER,
    revoked_at   INTEGER,
    created_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS channels (
    id           TEXT PRIMARY KEY,
    kind         TEXT NOT NULL CHECK (kind IN ('public', 'private', 'dm', 'group_dm')),
    name         TEXT,
    topic        TEXT NOT NULL DEFAULT '',
    description  TEXT NOT NULL DEFAULT '',
    dm_key       TEXT UNIQUE,
    is_archived  INTEGER NOT NULL DEFAULT 0,
    created_by   TEXT NOT NULL REFERENCES principals(id),
    created_at   INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_channels_name_unique
    ON channels(name)
    WHERE name IS NOT NULL;

CREATE TABLE IF NOT EXISTS channel_members (
    channel_id    TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    principal_id  TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    role          TEXT NOT NULL DEFAULT 'member' CHECK (role IN ('owner', 'member')),
    last_read_seq INTEGER NOT NULL DEFAULT 0,
    notify_pref   TEXT NOT NULL DEFAULT 'all' CHECK (notify_pref IN ('all', 'mentions', 'mute')),
    joined_at     INTEGER NOT NULL,
    PRIMARY KEY (channel_id, principal_id)
);

CREATE TABLE IF NOT EXISTS messages (
    id             TEXT PRIMARY KEY,
    channel_id     TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    thread_root_id TEXT REFERENCES messages(id) ON DELETE CASCADE,
    author_id      TEXT NOT NULL REFERENCES principals(id),
    client_nonce   TEXT,
    body           TEXT NOT NULL,
    blocks_json    TEXT NOT NULL DEFAULT '[]',
    reply_count    INTEGER NOT NULL DEFAULT 0,
    last_reply_at  INTEGER,
    edited_at      INTEGER,
    deleted_at     INTEGER,
    created_at     INTEGER NOT NULL,
    UNIQUE (author_id, client_nonce)
);

CREATE INDEX IF NOT EXISTS idx_messages_channel_created
    ON messages(channel_id, thread_root_id, created_at);

CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    message_id UNINDEXED,
    channel_id UNINDEXED,
    body,
    tokenize = 'unicode61'
);

CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts (message_id, channel_id, body)
    VALUES (new.id, new.channel_id, new.body);
END;

CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF body, deleted_at ON messages BEGIN
    DELETE FROM messages_fts WHERE message_id = old.id;
    INSERT INTO messages_fts (message_id, channel_id, body)
    SELECT new.id, new.channel_id, new.body WHERE new.deleted_at IS NULL;
END;

CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
    DELETE FROM messages_fts WHERE message_id = old.id;
END;

CREATE TABLE IF NOT EXISTS reactions (
    message_id   TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    principal_id TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    emoji        TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (message_id, principal_id, emoji)
);

CREATE TABLE IF NOT EXISTS pins (
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    pinned_by  TEXT NOT NULL REFERENCES principals(id),
    pinned_at  INTEGER NOT NULL,
    PRIMARY KEY (channel_id, message_id)
);

CREATE TABLE IF NOT EXISTS attachments (
    id           TEXT PRIMARY KEY,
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

CREATE TABLE IF NOT EXISTS interactive_prompts (
    id                  TEXT PRIMARY KEY,
    message_id          TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    channel_id          TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    thread_root_id      TEXT,
    creator_id          TEXT NOT NULL REFERENCES principals(id),
    target_principal_id TEXT REFERENCES principals(id),
    status              TEXT NOT NULL CHECK (status IN ('pending', 'resolved', 'expired', 'cancelled')),
    schema_json         TEXT NOT NULL,
    response_json       TEXT,
    resolved_by         TEXT REFERENCES principals(id),
    resolved_at         INTEGER,
    expires_at          INTEGER,
    created_at          INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS agent_cursors (
    principal_id   TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    consumer_name  TEXT NOT NULL DEFAULT 'default',
    last_acked_seq INTEGER NOT NULL DEFAULT 0,
    updated_at     INTEGER NOT NULL,
    PRIMARY KEY (principal_id, consumer_name)
);

CREATE TABLE IF NOT EXISTS events (
    seq            INTEGER PRIMARY KEY AUTOINCREMENT,
    event_type     TEXT NOT NULL,
    channel_id     TEXT,
    thread_root_id TEXT,
    actor_id       TEXT NOT NULL,
    payload_json   TEXT NOT NULL,
    created_at     INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_events_channel_seq ON events(channel_id, seq);
