use alting_protocol::MessageView;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::str::FromStr;

/// Local SQLite cache storing sync cursor (`last_seq`) and cached messages per workspace.
/// Foundation for Milestone 3 UniFFI client state.
#[derive(Debug, Clone)]
pub struct LocalCache {
    pool: SqlitePool,
}

impl LocalCache {
    pub async fn open(path: &str) -> Result<Self, sqlx::Error> {
        let url = if path.starts_with("sqlite:") {
            path.to_string()
        } else {
            format!("sqlite://{path}")
        };

        let opts = SqliteConnectOptions::from_str(&url)?
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);

        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await?;

        sqlx::query(
            "CREATE TABLE IF NOT EXISTS sync_state (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            )",
        )
        .execute(&pool)
        .await?;

        sqlx::query(
            "CREATE TABLE IF NOT EXISTS cached_messages (
                id         TEXT PRIMARY KEY,
                channel_id TEXT NOT NULL,
                json       TEXT NOT NULL,
                created_at INTEGER NOT NULL
            )",
        )
        .execute(&pool)
        .await?;

        Ok(Self { pool })
    }

    pub async fn last_seq(&self) -> Result<i64, sqlx::Error> {
        let row = sqlx::query("SELECT value FROM sync_state WHERE key = 'last_seq'")
            .fetch_optional(&self.pool)
            .await?;
        Ok(row
            .and_then(|r| r.try_get::<String, _>("value").ok())
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0))
    }

    pub async fn set_last_seq(&self, seq: i64) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO sync_state (key, value) VALUES ('last_seq', ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(seq.to_string())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn upsert_message(&self, msg: &MessageView) -> Result<(), sqlx::Error> {
        let json = serde_json::to_string(msg).unwrap_or_default();
        sqlx::query(
            "INSERT INTO cached_messages (id, channel_id, json, created_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET json = excluded.json",
        )
        .bind(msg.id.as_str())
        .bind(msg.channel_id.as_str())
        .bind(&json)
        .bind(msg.created_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
