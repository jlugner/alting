-- Durable per-agent wake event queue for wait_for_events / ack_events

CREATE TABLE IF NOT EXISTS agent_wake_events (
    seq                INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_principal_id TEXT NOT NULL REFERENCES principals(id) ON DELETE CASCADE,
    event_seq          INTEGER NOT NULL,
    trigger_json       TEXT NOT NULL,
    created_at         INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_agent_wake_events_agent_seq
    ON agent_wake_events(agent_principal_id, event_seq);
