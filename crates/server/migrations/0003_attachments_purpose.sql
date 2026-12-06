PRAGMA foreign_keys = OFF;
CREATE TABLE attachments_new (
    id           TEXT PRIMARY KEY,
    channel_id   TEXT REFERENCES channels(id) ON DELETE CASCADE,
    message_id   TEXT REFERENCES messages(id) ON DELETE SET NULL,
    uploader_id  TEXT NOT NULL REFERENCES principals(id),
    filename     TEXT NOT NULL,
    mime_type    TEXT NOT NULL,
    size_bytes   INTEGER NOT NULL,
    sha256       TEXT NOT NULL,
    storage_key  TEXT NOT NULL,
    purpose      TEXT NOT NULL DEFAULT 'channel' CHECK (purpose IN ('channel', 'avatar')),
    created_at   INTEGER NOT NULL
);
INSERT INTO attachments_new (id, channel_id, message_id, uploader_id, filename, mime_type, size_bytes, sha256, storage_key, purpose, created_at)
SELECT id, channel_id, message_id, uploader_id, filename, mime_type, size_bytes, sha256, storage_key, 'channel', created_at
FROM attachments;
DROP TABLE attachments;
ALTER TABLE attachments_new RENAME TO attachments;
CREATE INDEX IF NOT EXISTS idx_attachments_channel ON attachments (channel_id, created_at);
PRAGMA foreign_keys = ON;
