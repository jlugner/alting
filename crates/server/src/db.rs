use crate::auth::AuthPrincipal;
use crate::error::AppError;
use alting_protocol::{
    AgentConfigView, AgentInvokePolicy, AgentReadScope, ChannelId, ChannelKind, ChannelView,
    EventEnvelope, MessageBlock, MessageId, MessageView, PrincipalId, PrincipalKind, PrincipalView,
    ReactionGroup, TokenScope,
};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Row, Sqlite, SqlitePool, Transaction};
use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub async fn init_db(db_path: &str) -> Result<SqlitePool, sqlx::Error> {
    let url = if db_path.starts_with("sqlite:") {
        db_path.to_string()
    } else {
        format!("sqlite://{db_path}")
    };

    let options = SqliteConnectOptions::from_str(&url)?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10));

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;

    sqlx::migrate!("./migrations").run(&pool).await?;
    Ok(pool)
}

pub fn parse_principal_kind(s: &str) -> Result<PrincipalKind, AppError> {
    match s {
        "human" => Ok(PrincipalKind::Human),
        "agent" => Ok(PrincipalKind::Agent),
        "system" => Ok(PrincipalKind::System),
        other => Err(AppError::Internal(format!("unknown principal kind: {other}"))),
    }
}

pub fn parse_channel_kind(s: &str) -> Result<ChannelKind, AppError> {
    match s {
        "public" => Ok(ChannelKind::Public),
        "private" => Ok(ChannelKind::Private),
        "dm" => Ok(ChannelKind::Dm),
        "group_dm" => Ok(ChannelKind::GroupDm),
        other => Err(AppError::Internal(format!("unknown channel kind: {other}"))),
    }
}

pub fn parse_read_scope(s: &str) -> Result<AgentReadScope, AppError> {
    match s {
        "all_public" => Ok(AgentReadScope::AllPublic),
        "invited_only" => Ok(AgentReadScope::InvitedOnly),
        other => Err(AppError::Internal(format!("unknown read_scope: {other}"))),
    }
}

pub fn parse_invoke_policy(s: &str) -> Result<AgentInvokePolicy, AppError> {
    match s {
        "owner_only" => Ok(AgentInvokePolicy::OwnerOnly),
        "trusted" => Ok(AgentInvokePolicy::Trusted),
        "everyone" => Ok(AgentInvokePolicy::Everyone),
        other => Err(AppError::Internal(format!("unknown invoke_policy: {other}"))),
    }
}

pub async fn append_event(
    tx: &mut Transaction<'_, Sqlite>,
    event_type: &str,
    channel_id: Option<&ChannelId>,
    thread_root_id: Option<&MessageId>,
    actor_id: &PrincipalId,
    payload: serde_json::Value,
    created_at: i64,
) -> Result<EventEnvelope, AppError> {
    let payload_json = serde_json::to_string(&payload)
        .map_err(|e| AppError::Internal(format!("failed to serialize event payload: {e}")))?;

    let row = sqlx::query(
        "INSERT INTO events (event_type, channel_id, thread_root_id, actor_id, payload_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?)
         RETURNING seq",
    )
    .bind(event_type)
    .bind(channel_id.map(ChannelId::as_str))
    .bind(thread_root_id.map(MessageId::as_str))
    .bind(actor_id.as_str())
    .bind(&payload_json)
    .bind(created_at)
    .fetch_one(&mut **tx)
    .await?;

    let seq: i64 = row.try_get("seq")?;
    Ok(EventEnvelope {
        seq,
        event_type: event_type.to_string(),
        channel_id: channel_id.cloned(),
        thread_root_id: thread_root_id.cloned(),
        actor_id: actor_id.clone(),
        payload,
        created_at,
    })
}

pub async fn workspace_bootstrapped<'e, E>(executor: E) -> Result<bool, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query("SELECT EXISTS(SELECT 1 FROM human_accounts) AS bootstrapped")
        .fetch_one(executor)
        .await?;
    Ok(row.try_get("bootstrapped")?)
}

pub async fn current_head_seq(pool: &SqlitePool) -> Result<i64, AppError> {
    let row = sqlx::query("SELECT COALESCE(MAX(seq), 0) AS head_seq FROM events")
        .fetch_one(pool)
        .await?;
    Ok(row.try_get("head_seq")?)
}

pub async fn can_access_channel<'e, E>(
    executor: E,
    auth: &AuthPrincipal,
    channel_id: &ChannelId,
) -> Result<bool, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(
        "SELECT
            c.kind,
            EXISTS(
                SELECT 1 FROM channel_members cm
                WHERE cm.channel_id = c.id AND cm.principal_id = ?
            ) AS is_member
         FROM channels c
         WHERE c.id = ?",
    )
    .bind(auth.principal_id.as_str())
    .bind(channel_id.as_str())
    .fetch_optional(executor)
    .await?;

    let Some(row) = row else {
        return Err(AppError::NotFound(format!("channel not found: {channel_id}")));
    };

    let is_member: i64 = row.try_get("is_member")?;
    if is_member == 1 {
        return Ok(true);
    }

    let kind_str: String = row.try_get("kind")?;
    if kind_str == "public" {
        match auth.kind {
            PrincipalKind::Human | PrincipalKind::System => return Ok(true),
            PrincipalKind::Agent => {
                let allows_public = auth.read_scope == Some(AgentReadScope::AllPublic)
                    && auth.has_scope(TokenScope::ChannelsPublicRead);
                return Ok(allows_public);
            }
        }
    }

    Ok(false)
}

pub async fn authorized_channel_ids(
    pool: &SqlitePool,
    auth: &AuthPrincipal,
) -> Result<HashSet<String>, AppError> {
    let include_public = match auth.kind {
        PrincipalKind::Human | PrincipalKind::System => true,
        PrincipalKind::Agent => {
            auth.read_scope == Some(AgentReadScope::AllPublic)
                && auth.has_scope(TokenScope::ChannelsPublicRead)
        }
    };

    let rows = if include_public {
        sqlx::query(
            "SELECT DISTINCT c.id
             FROM channels c
             LEFT JOIN channel_members cm
               ON cm.channel_id = c.id AND cm.principal_id = ?
             WHERE c.kind = 'public' OR cm.principal_id IS NOT NULL",
        )
        .bind(auth.principal_id.as_str())
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query(
            "SELECT channel_id AS id
             FROM channel_members
             WHERE principal_id = ?",
        )
        .bind(auth.principal_id.as_str())
        .fetch_all(pool)
        .await?
    };

    let mut set = HashSet::with_capacity(rows.len());
    for row in rows {
        set.insert(row.try_get::<String, _>("id")?);
    }
    Ok(set)
}

pub async fn load_principal_view<'e, E>(
    executor: E,
    principal_id: &PrincipalId,
) -> Result<PrincipalView, AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(
        "SELECT
            p.id, p.kind, p.handle, p.display_name, p.avatar_url, p.bio, p.created_at,
            ac.owner_human_id
         FROM principals p
         LEFT JOIN agent_configs ac ON ac.principal_id = p.id
         WHERE p.id = ?",
    )
    .bind(principal_id.as_str())
    .fetch_optional(executor)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("principal not found: {principal_id}")))?;

    principal_view_from_row(&row)
}

pub fn principal_view_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<PrincipalView, AppError> {
    let id_str: String = row.try_get("id")?;
    let kind_str: String = row.try_get("kind")?;
    let owner_human_id = row
        .try_get::<Option<String>, _>("owner_human_id")?
        .map(|s| s.parse())
        .transpose()
        .map_err(|e| AppError::Internal(format!("invalid owner_human_id: {e}")))?;

    Ok(PrincipalView {
        id: id_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid principal id: {e}")))?,
        kind: parse_principal_kind(&kind_str)?,
        handle: row.try_get("handle")?,
        display_name: row.try_get("display_name")?,
        avatar_url: row.try_get("avatar_url")?,
        bio: row.try_get("bio")?,
        owner_human_id,
        created_at: row.try_get("created_at")?,
    })
}

pub fn channel_view_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<ChannelView, AppError> {
    let id_str: String = row.try_get("id")?;
    let kind_str: String = row.try_get("kind")?;
    let created_by_str: String = row.try_get("created_by")?;
    let is_archived: i64 = row.try_get("is_archived")?;
    let is_member: i64 = row.try_get("is_member")?;

    Ok(ChannelView {
        id: id_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid channel id: {e}")))?,
        kind: parse_channel_kind(&kind_str)?,
        name: row.try_get("name")?,
        topic: row.try_get("topic")?,
        description: row.try_get("description")?,
        is_archived: is_archived != 0,
        is_member: is_member != 0,
        created_by: created_by_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid created_by: {e}")))?,
        created_at: row.try_get("created_at")?,
    })
}

pub fn message_view_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<MessageView, AppError> {
    let id_str: String = row.try_get("msg_id")?;
    let channel_id_str: String = row.try_get("channel_id")?;
    let thread_root_id = row
        .try_get::<Option<String>, _>("thread_root_id")?
        .map(|s| s.parse())
        .transpose()
        .map_err(|e| AppError::Internal(format!("invalid thread_root_id: {e}")))?;

    let author_id_str: String = row.try_get("author_id")?;
    let author_kind_str: String = row.try_get("author_kind")?;
    let author_owner = row
        .try_get::<Option<String>, _>("author_owner_human_id")?
        .map(|s| s.parse())
        .transpose()
        .map_err(|e| AppError::Internal(format!("invalid author owner_human_id: {e}")))?;

    let author = PrincipalView {
        id: author_id_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid author_id: {e}")))?,
        kind: parse_principal_kind(&author_kind_str)?,
        handle: row.try_get("author_handle")?,
        display_name: row.try_get("author_display_name")?,
        avatar_url: row.try_get("author_avatar_url")?,
        bio: row.try_get("author_bio")?,
        owner_human_id: author_owner,
        created_at: row.try_get("author_created_at")?,
    };

    let blocks_json: String = row.try_get("blocks_json")?;
    let blocks: Vec<MessageBlock> = serde_json::from_str(&blocks_json)
        .map_err(|e| AppError::Internal(format!("invalid blocks_json: {e}")))?;

    Ok(MessageView {
        id: id_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid message id: {e}")))?,
        channel_id: channel_id_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid channel_id: {e}")))?,
        thread_root_id,
        author,
        client_nonce: row.try_get("client_nonce")?,
        body: row.try_get("body")?,
        blocks,
        reactions: Vec::new(),
        reply_count: row.try_get("reply_count")?,
        last_reply_at: row.try_get("last_reply_at")?,
        edited_at: row.try_get("edited_at")?,
        created_at: row.try_get("msg_created_at")?,
    })
}

pub async fn attach_reactions<'e, E>(
    executor: E,
    messages: &mut [MessageView],
) -> Result<(), AppError>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    if messages.is_empty() {
        return Ok(());
    }

    let ids: Vec<&str> = messages.iter().map(|m| m.id.as_str()).collect();
    let ids_json = serde_json::to_string(&ids)
        .map_err(|e| AppError::Internal(format!("failed to serialize message ids: {e}")))?;

    let rows = sqlx::query(
        "SELECT message_id, emoji, principal_id
         FROM reactions
         WHERE message_id IN (SELECT value FROM json_each(?))
         ORDER BY created_at ASC, principal_id ASC",
    )
    .bind(&ids_json)
    .fetch_all(executor)
    .await?;

    let mut grouped: HashMap<String, Vec<ReactionGroup>> = HashMap::new();
    for row in rows {
        let msg_id: String = row.try_get("message_id")?;
        let emoji: String = row.try_get("emoji")?;
        let principal_id: PrincipalId = row
            .try_get::<String, _>("principal_id")?
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid reaction principal_id: {e}")))?;

        let groups = grouped.entry(msg_id).or_default();
        if let Some(group) = groups.iter_mut().find(|g| g.emoji == emoji) {
            group.count += 1;
            group.principal_ids.push(principal_id);
        } else {
            groups.push(ReactionGroup {
                emoji,
                count: 1,
                principal_ids: vec![principal_id],
            });
        }
    }

    for msg in messages {
        if let Some(groups) = grouped.remove(msg.id.as_str()) {
            msg.reactions = groups;
        }
    }

    Ok(())
}

pub async fn load_message_view(
    pool: &SqlitePool,
    message_id: &MessageId,
) -> Result<MessageView, AppError> {
    let mut conn = pool.acquire().await?;
    load_message_view_conn(&mut conn, message_id).await
}

pub async fn load_message_view_conn(
    conn: &mut sqlx::SqliteConnection,
    message_id: &MessageId,
) -> Result<MessageView, AppError> {
    let row = sqlx::query(
        "SELECT
            m.id AS msg_id,
            m.channel_id,
            m.thread_root_id,
            m.client_nonce,
            m.body,
            m.blocks_json,
            m.reply_count,
            m.last_reply_at,
            m.edited_at,
            m.created_at AS msg_created_at,
            p.id AS author_id,
            p.kind AS author_kind,
            p.handle AS author_handle,
            p.display_name AS author_display_name,
            p.avatar_url AS author_avatar_url,
            p.bio AS author_bio,
            p.created_at AS author_created_at,
            ac.owner_human_id AS author_owner_human_id
         FROM messages m
         JOIN principals p ON p.id = m.author_id
         LEFT JOIN agent_configs ac ON ac.principal_id = p.id
         WHERE m.id = ?",
    )
    .bind(message_id.as_str())
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("message not found: {message_id}")))?;

    let mut msg = message_view_from_row(&row)?;
    attach_reactions(&mut *conn, std::slice::from_mut(&mut msg)).await?;
    Ok(msg)
}

pub fn agent_config_view_from_row(
    row: &sqlx::sqlite::SqliteRow,
) -> Result<AgentConfigView, AppError> {
    let principal = principal_view_from_row(row)?;
    let owner_str: String = row.try_get("owner_human_id")?;
    let read_scope_str: String = row.try_get("read_scope")?;
    let invoke_policy_str: String = row.try_get("invoke_policy")?;
    let is_active: i64 = row.try_get("is_active")?;

    Ok(AgentConfigView {
        principal,
        owner_human_id: owner_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid owner_human_id: {e}")))?,
        description: row.try_get("description")?,
        read_scope: parse_read_scope(&read_scope_str)?,
        invoke_policy: parse_invoke_policy(&invoke_policy_str)?,
        max_auto_turns: row.try_get("max_auto_turns")?,
        is_active: is_active != 0,
    })
}
