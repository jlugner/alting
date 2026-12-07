use crate::auth::AuthPrincipal;
use crate::db::{
    agent_config_view_from_row, append_event, attach_reactions, authorized_channel_ids,
    can_access_channel, channel_view_from_row, current_head_seq, load_message_view,
    load_message_view_conn, load_principal_view, message_view_from_row, now_millis,
    principal_view_from_row,
};
use crate::error::AppError;
use crate::hub::HubItem;
use crate::wakeup::{dispatch_message_wakeups, dispatch_prompt_resolved_wakeup};
use crate::AppState;
use alting_protocol::{
    AckEventsRequest, AckEventsResponse, AgentConfigView, ChannelId, ChannelKind, ChannelView,
    CreateChannelRequest, CreatePromptRequest, InteractivePromptView, ListMessagesQuery,
    ListMessagesResponse, ListPinsResponse, MarkReadResponse, MessageBlock, MessageId, MessageView,
    PrincipalId, PrincipalKind, PrincipalView, PromptId, PromptOption, PromptResolution,
    PromptStatus,
    PromptStyle, ResolvePromptRequest, SearchHit, SearchQuery, SearchResponse, SendMessageRequest,
    TokenScope, UpdateAgentRequest, UpdateMessageRequest, WaitEventsQuery, WaitEventsResponse,
    WakeTrigger,
};
use serde_json::json;
use sqlx::Row;
use std::time::Duration;

pub fn normalize_channel_name(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 48 {
        return Err(AppError::BadRequest(
            "channel name must be 1..=48 characters".to_string(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(AppError::BadRequest(
            "channel name may only contain lowercase letters, digits, '-' and '_'".to_string(),
        ));
    }
    Ok(trimmed)
}

pub async fn resolve_channel_id(
    state: &AppState,
    channel_ref: &str,
) -> Result<ChannelId, AppError> {
    if let Ok(id) = channel_ref.parse::<ChannelId>() {
        return Ok(id);
    }
    let slug = channel_ref.trim().trim_start_matches('#').to_ascii_lowercase();
    let row = sqlx::query("SELECT id FROM channels WHERE name = ?")
        .bind(&slug)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("channel not found: {channel_ref}")))?;
    let id_str: String = row.try_get("id")?;
    id_str
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid channel id in db: {e}")))
}

pub async fn resolve_principal_id(
    state: &AppState,
    principal_ref: &str,
) -> Result<PrincipalId, AppError> {
    if let Ok(id) = principal_ref.parse::<PrincipalId>() {
        return Ok(id);
    }
    let handle = principal_ref.trim().trim_start_matches('@').to_ascii_lowercase();
    let row = sqlx::query("SELECT id FROM principals WHERE handle = ?")
        .bind(&handle)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("principal not found: {principal_ref}")))?;
    let id_str: String = row.try_get("id")?;
    id_str
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid principal id in db: {e}")))
}

pub async fn svc_list_agents(
    state: &AppState,
    auth: &AuthPrincipal,
) -> Result<Vec<AgentConfigView>, AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;

    let rows = sqlx::query(
        "SELECT
            p.id, p.kind, p.handle, p.display_name, p.avatar_url, p.bio, p.created_at,
            ac.owner_human_id, ac.description, ac.read_scope, ac.invoke_policy, ac.max_auto_turns, ac.is_active
         FROM principals p
         JOIN agent_configs ac ON ac.principal_id = p.id
         ORDER BY p.handle ASC",
    )
    .fetch_all(&state.pool)
    .await?;

    let mut agents = Vec::with_capacity(rows.len());
    for row in rows {
        agents.push(agent_config_view_from_row(&row)?);
    }
    Ok(agents)
}

pub async fn svc_update_agent(
    state: &AppState,
    auth: &AuthPrincipal,
    agent_ref: &str,
    req: UpdateAgentRequest,
) -> Result<AgentConfigView, AppError> {
    if auth.kind != PrincipalKind::Human {
        return Err(AppError::Forbidden(
            "only human accounts can update bot configuration".to_string(),
        ));
    }

    let agent_id = resolve_principal_id(state, agent_ref).await?;
    let mut tx = state.pool.begin().await?;

    let row = sqlx::query(
        "SELECT owner_human_id, description, read_scope, invoke_policy, webhook_url, webhook_secret, max_auto_turns, is_active
         FROM agent_configs WHERE principal_id = ?",
    )
    .bind(agent_id.as_str())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("bot not found: {agent_ref}")))?;

    let owner_id: String = row.try_get("owner_human_id")?;
    if owner_id != auth.principal_id.as_str() {
        return Err(AppError::Forbidden(
            "only the bot's owner can update its configuration".to_string(),
        ));
    }

    let description = req
        .description
        .unwrap_or(row.try_get::<String, _>("description")?);
    let read_scope_str = match req.read_scope {
        Some(rs) => rs.as_str().to_string(),
        None => row.try_get::<String, _>("read_scope")?,
    };
    let invoke_policy_str = match req.invoke_policy {
        Some(ip) => ip.as_str().to_string(),
        None => row.try_get::<String, _>("invoke_policy")?,
    };
    let webhook_url: Option<String> = match req.webhook_url {
        Some(v) => v,
        None => row.try_get("webhook_url")?,
    };
    let webhook_secret: Option<String> = match req.webhook_secret {
        Some(v) => v,
        None => row.try_get("webhook_secret")?,
    };
    let max_auto_turns = req
        .max_auto_turns
        .unwrap_or(row.try_get::<i64, _>("max_auto_turns")?)
        .max(1);
    let is_active = match req.is_active {
        Some(active) => i64::from(active),
        None => row.try_get::<i64, _>("is_active")?,
    };
    let now = now_millis();

    sqlx::query(
        "UPDATE agent_configs
         SET description = ?, read_scope = ?, invoke_policy = ?,
             webhook_url = ?, webhook_secret = ?, max_auto_turns = ?, is_active = ?, updated_at = ?
         WHERE principal_id = ?",
    )
    .bind(&description)
    .bind(&read_scope_str)
    .bind(&invoke_policy_str)
    .bind(webhook_url.as_deref())
    .bind(webhook_secret.as_deref())
    .bind(max_auto_turns)
    .bind(is_active)
    .bind(now)
    .bind(agent_id.as_str())
    .execute(&mut *tx)
    .await?;

    match req.avatar_url {
        Some(opt_avatar) => {
            let normalized = opt_avatar
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty());
            sqlx::query("UPDATE principals SET bio = ?, avatar_url = ? WHERE id = ?")
                .bind(&description)
                .bind(normalized.as_deref())
                .bind(agent_id.as_str())
                .execute(&mut *tx)
                .await?;
        }
        None => {
            sqlx::query("UPDATE principals SET bio = ? WHERE id = ?")
                .bind(&description)
                .bind(agent_id.as_str())
                .execute(&mut *tx)
                .await?;
        }
    }

    if let Some(callers) = req.trusted_callers {
        sqlx::query("DELETE FROM agent_trusted_callers WHERE agent_principal_id = ?")
            .bind(agent_id.as_str())
            .execute(&mut *tx)
            .await?;
        for caller_id in callers {
            sqlx::query(
                "INSERT OR IGNORE INTO agent_trusted_callers (agent_principal_id, caller_principal_id, added_at)
                 VALUES (?, ?, ?)",
            )
            .bind(agent_id.as_str())
            .bind(caller_id.as_str())
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
    }

    let updated = sqlx::query(
        "SELECT
            p.id, p.kind, p.handle, p.display_name, p.avatar_url, p.bio, p.created_at,
            ac.owner_human_id, ac.description, ac.read_scope, ac.invoke_policy, ac.max_auto_turns, ac.is_active
         FROM principals p
         JOIN agent_configs ac ON ac.principal_id = p.id
         WHERE p.id = ?",
    )
    .bind(agent_id.as_str())
    .fetch_one(&mut *tx)
    .await?;

    let view = agent_config_view_from_row(&updated)?;
    tx.commit().await?;
    Ok(view)
}

pub async fn svc_list_principals(
    state: &AppState,
    auth: &AuthPrincipal,
) -> Result<Vec<PrincipalView>, AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;

    let rows = sqlx::query(
        "SELECT
            p.id, p.kind, p.handle, p.display_name, p.avatar_url, p.bio, p.created_at,
            ac.owner_human_id
         FROM principals p
         LEFT JOIN agent_configs ac ON ac.principal_id = p.id
         ORDER BY p.kind ASC, p.handle ASC",
    )
    .fetch_all(&state.pool)
    .await?;

    let mut principals = Vec::with_capacity(rows.len());
    for row in rows {
        principals.push(principal_view_from_row(&row)?);
    }
    Ok(principals)
}

pub struct ChannelList {
    pub channels: Vec<ChannelView>,
    pub head_seq: i64,
}

pub async fn svc_list_channels(
    state: &AppState,
    auth: &AuthPrincipal,
) -> Result<ChannelList, AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;

    let include_public = match auth.kind {
        PrincipalKind::Human | PrincipalKind::System => true,
        PrincipalKind::Agent => {
            auth.read_scope == Some(alting_protocol::AgentReadScope::AllPublic)
                && auth.has_scope(TokenScope::ChannelsPublicRead)
        }
    };

    let mut tx = state.pool.begin().await?;
    let rows = if include_public {
        sqlx::query(
            "SELECT
                c.id,
                c.kind,
                CASE WHEN c.kind = 'dm' AND c.name IS NULL THEN COALESCE(
                    (SELECT '@' || p.handle
                     FROM channel_members cm2
                     JOIN principals p ON p.id = cm2.principal_id
                     WHERE cm2.channel_id = c.id AND cm2.principal_id != ?
                     LIMIT 1),
                    '@' || ?
                ) ELSE c.name END AS name,
                c.topic, c.description, c.is_archived, c.created_by, c.created_at,
                CASE WHEN cm.principal_id IS NOT NULL THEN 1 ELSE 0 END AS is_member,
                COALESCE(cm.last_read_seq, 0) AS last_read_seq,
                (
                    SELECT COUNT(*)
                    FROM events e
                    INNER JOIN messages m
                      ON m.id = json_extract(e.payload_json, '$.id')
                    WHERE e.channel_id = c.id
                      AND e.event_type = 'message.created'
                      AND e.thread_root_id IS NULL
                      AND e.actor_id != ?
                      AND e.seq > COALESCE(cm.last_read_seq, 0)
                      AND m.deleted_at IS NULL
                ) AS unread_count
             FROM channels c
             LEFT JOIN channel_members cm
               ON cm.channel_id = c.id AND cm.principal_id = ?
             WHERE c.kind = 'public' OR cm.principal_id IS NOT NULL
             ORDER BY c.created_at ASC",
        )
        .bind(auth.principal_id.as_str())
        .bind(&auth.handle)
        .bind(auth.principal_id.as_str())
        .bind(auth.principal_id.as_str())
        .fetch_all(&mut *tx)
        .await?
    } else {
        sqlx::query(
            "SELECT
                c.id,
                c.kind,
                CASE WHEN c.kind = 'dm' AND c.name IS NULL THEN COALESCE(
                    (SELECT '@' || p.handle
                     FROM channel_members cm2
                     JOIN principals p ON p.id = cm2.principal_id
                     WHERE cm2.channel_id = c.id AND cm2.principal_id != ?
                     LIMIT 1),
                    '@' || ?
                ) ELSE c.name END AS name,
                c.topic, c.description, c.is_archived, c.created_by, c.created_at,
                1 AS is_member,
                COALESCE(cm.last_read_seq, 0) AS last_read_seq,
                (
                    SELECT COUNT(*)
                    FROM events e
                    INNER JOIN messages m
                      ON m.id = json_extract(e.payload_json, '$.id')
                    WHERE e.channel_id = c.id
                      AND e.event_type = 'message.created'
                      AND e.thread_root_id IS NULL
                      AND e.actor_id != ?
                      AND e.seq > COALESCE(cm.last_read_seq, 0)
                      AND m.deleted_at IS NULL
                ) AS unread_count
             FROM channels c
             JOIN channel_members cm
               ON cm.channel_id = c.id AND cm.principal_id = ?
             ORDER BY c.created_at ASC",
        )
        .bind(auth.principal_id.as_str())
        .bind(&auth.handle)
        .bind(auth.principal_id.as_str())
        .bind(auth.principal_id.as_str())
        .fetch_all(&mut *tx)
        .await?
    };

    let head_row = sqlx::query("SELECT COALESCE(MAX(seq), 0) AS head_seq FROM events")
        .fetch_one(&mut *tx)
        .await?;
    let head_seq: i64 = head_row.try_get("head_seq")?;
    tx.commit().await?;

    let mut channels = Vec::with_capacity(rows.len());
    for row in rows {
        channels.push(channel_view_from_row(&row)?);
    }
    Ok(ChannelList { channels, head_seq })
}

pub async fn svc_mark_channel_read(
    state: &AppState,
    auth: &AuthPrincipal,
    channel_ref: &str,
) -> Result<MarkReadResponse, AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;
    let channel_id = resolve_channel_id(state, channel_ref).await?;
    if !can_access_channel(&state.pool, auth, &channel_id).await? {
        return Err(AppError::Forbidden(
            "you do not have access to this channel".to_string(),
        ));
    }

    let now = now_millis();
    sqlx::query(
        "INSERT OR IGNORE INTO channel_members (channel_id, principal_id, role, joined_at)
         VALUES (?, ?, 'member', ?)",
    )
    .bind(channel_id.as_str())
    .bind(auth.principal_id.as_str())
    .bind(now)
    .execute(&state.pool)
    .await?;

    let seq_row = sqlx::query(
        "SELECT COALESCE(MAX(seq), 0) AS seq
         FROM events
         WHERE channel_id = ? AND event_type = 'message.created'",
    )
    .bind(channel_id.as_str())
    .fetch_one(&state.pool)
    .await?;
    let seq: i64 = seq_row.try_get("seq")?;

    sqlx::query(
        "UPDATE channel_members
         SET last_read_seq = MAX(last_read_seq, ?)
         WHERE channel_id = ? AND principal_id = ?",
    )
    .bind(seq)
    .bind(channel_id.as_str())
    .bind(auth.principal_id.as_str())
    .execute(&state.pool)
    .await?;

    let stored = sqlx::query(
        "SELECT last_read_seq FROM channel_members WHERE channel_id = ? AND principal_id = ?",
    )
    .bind(channel_id.as_str())
    .bind(auth.principal_id.as_str())
    .fetch_one(&state.pool)
    .await?;

    Ok(MarkReadResponse {
        channel_id,
        last_read_seq: stored.try_get("last_read_seq")?,
    })
}

pub async fn svc_open_dm(
    state: &AppState,
    auth: &AuthPrincipal,
    target_ref: &str,
) -> Result<ChannelView, AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let target_id = resolve_principal_id(state, target_ref).await?;
    let peer = load_principal_view(&state.pool, &target_id).await?;

    let (a, b) = if auth.principal_id.as_str() <= target_id.as_str() {
        (auth.principal_id.as_str(), target_id.as_str())
    } else {
        (target_id.as_str(), auth.principal_id.as_str())
    };
    let dm_key = format!("dm:{a}:{b}");

    let mut tx = state.pool.begin().await?;
    if let Some(row) = sqlx::query(
        "SELECT
            c.id, c.kind, c.name, c.topic, c.description, c.is_archived, c.created_by, c.created_at,
            EXISTS(
                SELECT 1 FROM channel_members cm
                WHERE cm.channel_id = c.id AND cm.principal_id = ?
            ) AS is_member,
            0 AS last_read_seq,
            0 AS unread_count
         FROM channels c
         WHERE c.dm_key = ?",
    )
    .bind(auth.principal_id.as_str())
    .bind(&dm_key)
    .fetch_optional(&mut *tx)
    .await?
    {
        let mut channel = channel_view_from_row(&row)?;
        if !channel.is_member {
            let now = now_millis();
            sqlx::query(
                "INSERT OR IGNORE INTO channel_members (channel_id, principal_id, role, joined_at)
                 VALUES (?, ?, 'member', ?)",
            )
            .bind(channel.id.as_str())
            .bind(auth.principal_id.as_str())
            .bind(now)
            .execute(&mut *tx)
            .await?;
            channel.is_member = true;
        }
        if channel.name.is_none() {
            channel.name = Some(format!("@{}", peer.handle));
        }
        tx.commit().await?;
        return Ok(channel);
    }

    let channel_id = ChannelId::new();
    let now = now_millis();

    sqlx::query(
        "INSERT INTO channels (id, kind, name, topic, description, dm_key, created_by, created_at)
         VALUES (?, 'dm', NULL, '', '', ?, ?, ?)",
    )
    .bind(channel_id.as_str())
    .bind(&dm_key)
    .bind(auth.principal_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT OR IGNORE INTO channel_members (channel_id, principal_id, role, joined_at)
         VALUES (?, ?, 'owner', ?)",
    )
    .bind(channel_id.as_str())
    .bind(auth.principal_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT OR IGNORE INTO channel_members (channel_id, principal_id, role, joined_at)
         VALUES (?, ?, 'member', ?)",
    )
    .bind(channel_id.as_str())
    .bind(target_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let channel = ChannelView {
        id: channel_id.clone(),
        kind: ChannelKind::Dm,
        name: Some(format!("@{}", peer.handle)),
        topic: String::new(),
        description: String::new(),
        is_archived: false,
        is_member: true,
        created_by: auth.principal_id.clone(),
        created_at: now,
        last_read_seq: 0,
        unread_count: 0,
    };

    let event = append_event(
        &mut tx,
        "channel.created",
        Some(&channel_id),
        None,
        &auth.principal_id,
        serde_json::to_value(&channel)
            .map_err(|e| AppError::Internal(format!("serialize dm channel event: {e}")))?,
        now,
    )
    .await?;

    tx.commit().await?;
    state.hub.publish_event(event);

    Ok(channel)
}

pub async fn svc_create_channel(
    state: &AppState,
    auth: &AuthPrincipal,
    req: CreateChannelRequest,
) -> Result<ChannelView, AppError> {
    auth.require_scope(TokenScope::ChannelsManage)?;

    if matches!(req.kind, ChannelKind::Dm | ChannelKind::GroupDm) {
        return Err(AppError::BadRequest(
            "use DM endpoint for direct messages".to_string(),
        ));
    }

    let name = normalize_channel_name(&req.name)?;
    let topic = req.topic.unwrap_or_default();
    let description = req.description.unwrap_or_default();
    let channel_id = ChannelId::new();
    let now = now_millis();

    let mut tx = state.pool.begin().await?;

    let existing = sqlx::query("SELECT 1 FROM channels WHERE name = ?")
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await?;
    if existing.is_some() {
        return Err(AppError::Conflict(format!(
            "channel '#{name}' already exists"
        )));
    }

    sqlx::query(
        "INSERT INTO channels (id, kind, name, topic, description, created_by, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(channel_id.as_str())
    .bind(req.kind.as_str())
    .bind(&name)
    .bind(&topic)
    .bind(&description)
    .bind(auth.principal_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO channel_members (channel_id, principal_id, role, joined_at)
         VALUES (?, ?, 'owner', ?)",
    )
    .bind(channel_id.as_str())
    .bind(auth.principal_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let channel = ChannelView {
        id: channel_id.clone(),
        kind: req.kind,
        name: Some(name),
        topic,
        description,
        is_archived: false,
        is_member: true,
        created_by: auth.principal_id.clone(),
        created_at: now,
        last_read_seq: 0,
        unread_count: 0,
    };

    let event = append_event(
        &mut tx,
        "channel.created",
        Some(&channel_id),
        None,
        &auth.principal_id,
        serde_json::to_value(&channel)
            .map_err(|e| AppError::Internal(format!("serialize channel event: {e}")))?,
        now,
    )
    .await?;

    tx.commit().await?;
    state.hub.publish_event(event);

    Ok(channel)
}

pub async fn svc_send_message(
    state: &AppState,
    auth: &AuthPrincipal,
    channel_ref: &str,
    req: SendMessageRequest,
) -> Result<MessageView, AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let channel_id = resolve_channel_id(state, channel_ref).await?;

    if !can_access_channel(&state.pool, auth, &channel_id).await? {
        return Err(AppError::Forbidden(format!(
            "no access to channel {channel_ref}"
        )));
    }

    if req.body.trim().is_empty() && req.blocks.is_empty() {
        return Err(AppError::BadRequest(
            "message body or blocks must not be empty".to_string(),
        ));
    }

    if let Some(nonce) = req.client_nonce.as_deref() {
        if let Some(row) = sqlx::query(
            "SELECT id FROM messages WHERE author_id = ? AND client_nonce = ?",
        )
        .bind(auth.principal_id.as_str())
        .bind(nonce)
        .fetch_optional(&state.pool)
        .await?
        {
            let existing_id: String = row.try_get("id")?;
            let existing_msg_id: MessageId = existing_id
                .parse()
                .map_err(|e| AppError::Internal(format!("invalid message id: {e}")))?;
            return load_message_view(&state.pool, &existing_msg_id).await;
        }
    }

    let mut tx = state.pool.begin().await?;
    let now = now_millis();

    if let Some(root_id) = &req.thread_root_id {
        let root_row = sqlx::query(
            "SELECT channel_id, thread_root_id FROM messages WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(root_id.as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("thread root not found: {root_id}")))?;

        let root_channel: String = root_row.try_get("channel_id")?;
        if root_channel != channel_id.as_str() {
            return Err(AppError::BadRequest(
                "thread_root_id belongs to a different channel".to_string(),
            ));
        }
        let nested: Option<String> = root_row.try_get("thread_root_id")?;
        if nested.is_some() {
            return Err(AppError::BadRequest(
                "nested threads are not supported; reply to the top-level thread_root_id"
                    .to_string(),
            ));
        }
    }

    let msg_id = MessageId::new();
    let stored_body = if req.body.trim().is_empty() {
        ""
    } else {
        req.body.as_str()
    };
    let blocks_json = serde_json::to_string(&req.blocks)
        .map_err(|e| AppError::Internal(format!("failed to serialize blocks: {e}")))?;

    sqlx::query(
        "INSERT INTO messages (id, channel_id, thread_root_id, author_id, client_nonce, body, blocks_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(msg_id.as_str())
    .bind(channel_id.as_str())
    .bind(req.thread_root_id.as_ref().map(MessageId::as_str))
    .bind(auth.principal_id.as_str())
    .bind(req.client_nonce.as_deref())
    .bind(stored_body)
    .bind(&blocks_json)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    if let Some(root_id) = &req.thread_root_id {
        sqlx::query(
            "UPDATE messages
             SET reply_count = reply_count + 1,
                 last_reply_at = ?
             WHERE id = ?",
        )
        .bind(now)
        .bind(root_id.as_str())
        .execute(&mut *tx)
        .await?;
    }

    let message = load_message_view_conn(&mut *tx, &msg_id).await?;
    let event = append_event(
        &mut tx,
        "message.created",
        Some(&channel_id),
        req.thread_root_id.as_ref(),
        &auth.principal_id,
        serde_json::to_value(&message)
            .map_err(|e| AppError::Internal(format!("serialize message event: {e}")))?,
        now,
    )
    .await?;

    let seq = event.seq;
    tx.commit().await?;
    state.hub.publish_event(event);
    dispatch_message_wakeups(state, &message, seq).await?;

    Ok(message)
}

pub async fn svc_update_message(
    state: &AppState,
    auth: &AuthPrincipal,
    msg_id: &MessageId,
    req: UpdateMessageRequest,
) -> Result<MessageView, AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let existing = load_message_view(&state.pool, msg_id).await?;
    if existing.author.id != auth.principal_id {
        return Err(AppError::Forbidden(
            "only the message author can edit a message".to_string(),
        ));
    }

    let body = req.body.unwrap_or(existing.body);
    let blocks = req.blocks.unwrap_or(existing.blocks);
    let blocks_json = serde_json::to_string(&blocks)
        .map_err(|e| AppError::Internal(format!("serialize blocks: {e}")))?;
    let now = now_millis();

    let mut tx = state.pool.begin().await?;
    sqlx::query("UPDATE messages SET body = ?, blocks_json = ?, edited_at = ? WHERE id = ?")
        .bind(&body)
        .bind(&blocks_json)
        .bind(now)
        .bind(msg_id.as_str())
        .execute(&mut *tx)
        .await?;

    let updated = load_message_view_conn(&mut *tx, msg_id).await?;
    let event = append_event(
        &mut tx,
        "message.updated",
        Some(&updated.channel_id),
        updated.thread_root_id.as_ref(),
        &auth.principal_id,
        serde_json::to_value(&updated)
            .map_err(|e| AppError::Internal(format!("serialize message event: {e}")))?,
        now,
    )
    .await?;

    tx.commit().await?;
    state.hub.publish_event(event);
    Ok(updated)
}

pub async fn svc_delete_message(
    state: &AppState,
    auth: &AuthPrincipal,
    msg_id: &MessageId,
) -> Result<(), AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let existing = load_message_view(&state.pool, msg_id).await?;
    if existing.author.id != auth.principal_id {
        return Err(AppError::Forbidden(
            "only the message author can delete a message".to_string(),
        ));
    }

    let now = now_millis();
    let mut tx = state.pool.begin().await?;
    sqlx::query("UPDATE messages SET deleted_at = ? WHERE id = ?")
        .bind(now)
        .bind(msg_id.as_str())
        .execute(&mut *tx)
        .await?;

    let event = append_event(
        &mut tx,
        "message.deleted",
        Some(&existing.channel_id),
        existing.thread_root_id.as_ref(),
        &auth.principal_id,
        json!({ "message_id": msg_id, "channel_id": existing.channel_id }),
        now,
    )
    .await?;

    tx.commit().await?;
    state.hub.publish_event(event);
    Ok(())
}

pub async fn svc_list_messages(
    state: &AppState,
    auth: &AuthPrincipal,
    channel_ref: &str,
    query: ListMessagesQuery,
) -> Result<ListMessagesResponse, AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;
    let channel_id = resolve_channel_id(state, channel_ref).await?;

    if !can_access_channel(&state.pool, auth, &channel_id).await? {
        return Err(AppError::Forbidden(format!(
            "no access to channel {channel_ref}"
        )));
    }

    let limit = query.limit.unwrap_or(50).clamp(1, 100) as i64;
    let fetch_limit = limit + 1;

    let rows = match (&query.thread_root_id, &query.before) {
        (Some(root_id), Some(before_id)) => {
            sqlx::query(
                "SELECT
                    m.id AS msg_id, m.channel_id, m.thread_root_id, m.client_nonce, m.body, m.blocks_json,
                    m.reply_count, m.last_reply_at, m.edited_at, m.created_at AS msg_created_at,
                    p.id AS author_id, p.kind AS author_kind, p.handle AS author_handle,
                    p.display_name AS author_display_name, p.avatar_url AS author_avatar_url,
                    p.bio AS author_bio, p.created_at AS author_created_at,
                    ac.owner_human_id AS author_owner_human_id
                 FROM messages m
                 JOIN principals p ON p.id = m.author_id
                 LEFT JOIN agent_configs ac ON ac.principal_id = p.id
                 WHERE m.channel_id = ? AND m.thread_root_id = ? AND m.deleted_at IS NULL AND m.id < ?
                 ORDER BY m.id DESC
                 LIMIT ?",
            )
            .bind(channel_id.as_str())
            .bind(root_id.as_str())
            .bind(before_id.as_str())
            .bind(fetch_limit)
            .fetch_all(&state.pool)
            .await?
        }
        (Some(root_id), None) => {
            sqlx::query(
                "SELECT
                    m.id AS msg_id, m.channel_id, m.thread_root_id, m.client_nonce, m.body, m.blocks_json,
                    m.reply_count, m.last_reply_at, m.edited_at, m.created_at AS msg_created_at,
                    p.id AS author_id, p.kind AS author_kind, p.handle AS author_handle,
                    p.display_name AS author_display_name, p.avatar_url AS author_avatar_url,
                    p.bio AS author_bio, p.created_at AS author_created_at,
                    ac.owner_human_id AS author_owner_human_id
                 FROM messages m
                 JOIN principals p ON p.id = m.author_id
                 LEFT JOIN agent_configs ac ON ac.principal_id = p.id
                 WHERE m.channel_id = ? AND m.thread_root_id = ? AND m.deleted_at IS NULL
                 ORDER BY m.id DESC
                 LIMIT ?",
            )
            .bind(channel_id.as_str())
            .bind(root_id.as_str())
            .bind(fetch_limit)
            .fetch_all(&state.pool)
            .await?
        }
        (None, Some(before_id)) => {
            sqlx::query(
                "SELECT
                    m.id AS msg_id, m.channel_id, m.thread_root_id, m.client_nonce, m.body, m.blocks_json,
                    m.reply_count, m.last_reply_at, m.edited_at, m.created_at AS msg_created_at,
                    p.id AS author_id, p.kind AS author_kind, p.handle AS author_handle,
                    p.display_name AS author_display_name, p.avatar_url AS author_avatar_url,
                    p.bio AS author_bio, p.created_at AS author_created_at,
                    ac.owner_human_id AS author_owner_human_id
                 FROM messages m
                 JOIN principals p ON p.id = m.author_id
                 LEFT JOIN agent_configs ac ON ac.principal_id = p.id
                 WHERE m.channel_id = ? AND m.thread_root_id IS NULL AND m.deleted_at IS NULL AND m.id < ?
                 ORDER BY m.id DESC
                 LIMIT ?",
            )
            .bind(channel_id.as_str())
            .bind(before_id.as_str())
            .bind(fetch_limit)
            .fetch_all(&state.pool)
            .await?
        }
        (None, None) => {
            sqlx::query(
                "SELECT
                    m.id AS msg_id, m.channel_id, m.thread_root_id, m.client_nonce, m.body, m.blocks_json,
                    m.reply_count, m.last_reply_at, m.edited_at, m.created_at AS msg_created_at,
                    p.id AS author_id, p.kind AS author_kind, p.handle AS author_handle,
                    p.display_name AS author_display_name, p.avatar_url AS author_avatar_url,
                    p.bio AS author_bio, p.created_at AS author_created_at,
                    ac.owner_human_id AS author_owner_human_id
                 FROM messages m
                 JOIN principals p ON p.id = m.author_id
                 LEFT JOIN agent_configs ac ON ac.principal_id = p.id
                 WHERE m.channel_id = ? AND m.thread_root_id IS NULL AND m.deleted_at IS NULL
                 ORDER BY m.id DESC
                 LIMIT ?",
            )
            .bind(channel_id.as_str())
            .bind(fetch_limit)
            .fetch_all(&state.pool)
            .await?
        }
    };

    let has_more = rows.len() as i64 > limit;
    let mut messages = Vec::new();
    for row in rows.into_iter().take(limit as usize) {
        messages.push(message_view_from_row(&row)?);
    }
    messages.reverse();
    attach_reactions(&state.pool, &mut messages).await?;
    let next_cursor = if has_more {
        messages.first().map(|m| m.id.clone())
    } else {
        None
    };

    Ok(ListMessagesResponse {
        channel_id,
        messages,
        has_more,
        next_cursor,
    })
}

pub async fn svc_read_thread(
    state: &AppState,
    auth: &AuthPrincipal,
    root_id: &MessageId,
    limit: Option<u32>,
) -> Result<(MessageView, Vec<MessageView>), AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;
    let root = load_message_view(&state.pool, root_id).await?;
    if !can_access_channel(&state.pool, auth, &root.channel_id).await? {
        return Err(AppError::Forbidden(format!(
            "no access to channel {}",
            root.channel_id
        )));
    }
    let replies = svc_list_messages(
        state,
        auth,
        root.channel_id.as_str(),
        ListMessagesQuery {
            limit: Some(limit.unwrap_or(50)),
            before: None,
            thread_root_id: Some(root_id.clone()),
        },
    )
    .await?;
    Ok((root, replies.messages))
}

pub async fn svc_search_messages(
    state: &AppState,
    auth: &AuthPrincipal,
    query: SearchQuery,
) -> Result<SearchResponse, AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;
    let q = query.q.trim();
    if q.is_empty() {
        return Err(AppError::BadRequest(
            "search query 'q' must not be empty".to_string(),
        ));
    }

    let authorized = authorized_channel_ids(&state.pool, auth).await?;
    if let Some(ch_id) = &query.channel_id {
        if !authorized.contains(ch_id.as_str()) {
            return Err(AppError::Forbidden(format!(
                "no access to channel {ch_id}"
            )));
        }
    }

    let limit = query.limit.unwrap_or(20).clamp(1, 50) as i64;
    let fetch_limit = limit * 4;

    let rows = sqlx::query(
        "SELECT
            m.id AS msg_id, m.channel_id, m.thread_root_id, m.client_nonce, m.body, m.blocks_json,
            m.reply_count, m.last_reply_at, m.edited_at, m.created_at AS msg_created_at,
            p.id AS author_id, p.kind AS author_kind, p.handle AS author_handle,
            p.display_name AS author_display_name, p.avatar_url AS author_avatar_url,
            p.bio AS author_bio, p.created_at AS author_created_at,
            ac.owner_human_id AS author_owner_human_id,
            c.name AS channel_name
         FROM messages_fts f
         JOIN messages m ON m.id = f.message_id
         JOIN channels c ON c.id = m.channel_id
         JOIN principals p ON p.id = m.author_id
         LEFT JOIN agent_configs ac ON ac.principal_id = p.id
         WHERE messages_fts MATCH ? AND m.deleted_at IS NULL
         ORDER BY m.created_at DESC
         LIMIT ?",
    )
    .bind(q)
    .bind(fetch_limit)
    .fetch_all(&state.pool)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(db_err) if db_err.message().contains("fts5") => {
            AppError::BadRequest(format!("invalid search query: {}", db_err.message()))
        }
        other => AppError::Database(other),
    })?;

    let mut messages = Vec::new();
    let mut channel_names = Vec::new();
    for row in rows {
        let ch_id: String = row.try_get("channel_id")?;
        if !authorized.contains(&ch_id) {
            continue;
        }
        if let Some(filter_ch) = &query.channel_id {
            if filter_ch.as_str() != ch_id {
                continue;
            }
        }
        let channel_name: Option<String> = row.try_get("channel_name")?;
        let message = message_view_from_row(&row)?;
        messages.push(message);
        channel_names.push(channel_name);
        if messages.len() >= limit as usize {
            break;
        }
    }

    attach_reactions(&state.pool, &mut messages).await?;
    let hits = messages
        .into_iter()
        .zip(channel_names)
        .map(|(message, channel_name)| SearchHit {
            message,
            channel_name,
        })
        .collect();

    Ok(SearchResponse { hits })
}

pub async fn svc_add_reaction(
    state: &AppState,
    auth: &AuthPrincipal,
    msg_id: &MessageId,
    emoji: &str,
) -> Result<MessageView, AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let msg = load_message_view(&state.pool, msg_id).await?;
    if !can_access_channel(&state.pool, auth, &msg.channel_id).await? {
        return Err(AppError::Forbidden("no access to message channel".to_string()));
    }
    let trimmed = emoji.trim();
    if trimmed.is_empty() {
        return Err(AppError::BadRequest("emoji must not be empty".to_string()));
    }
    let now = now_millis();
    let mut tx = state.pool.begin().await?;
    sqlx::query(
        "INSERT OR IGNORE INTO reactions (message_id, principal_id, emoji, created_at)
         VALUES (?, ?, ?, ?)",
    )
    .bind(msg_id.as_str())
    .bind(auth.principal_id.as_str())
    .bind(trimmed)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let updated = load_message_view_conn(&mut *tx, msg_id).await?;
    let reaction_event = append_event(
        &mut tx,
        "reaction.added",
        Some(&msg.channel_id),
        msg.thread_root_id.as_ref(),
        &auth.principal_id,
        json!({ "message_id": msg_id, "principal_id": auth.principal_id, "emoji": trimmed }),
        now,
    )
    .await?;
    let msg_event = append_event(
        &mut tx,
        "message.updated",
        Some(&updated.channel_id),
        updated.thread_root_id.as_ref(),
        &auth.principal_id,
        serde_json::to_value(&updated)
            .map_err(|e| AppError::Internal(format!("serialize message event: {e}")))?,
        now,
    )
    .await?;
    tx.commit().await?;
    state.hub.publish_event(reaction_event);
    state.hub.publish_event(msg_event);
    Ok(updated)
}

pub async fn svc_remove_reaction(
    state: &AppState,
    auth: &AuthPrincipal,
    msg_id: &MessageId,
    emoji: &str,
) -> Result<MessageView, AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let msg = load_message_view(&state.pool, msg_id).await?;
    if !can_access_channel(&state.pool, auth, &msg.channel_id).await? {
        return Err(AppError::Forbidden("no access to message channel".to_string()));
    }
    let trimmed = emoji.trim();
    let now = now_millis();
    let mut tx = state.pool.begin().await?;
    sqlx::query("DELETE FROM reactions WHERE message_id = ? AND principal_id = ? AND emoji = ?")
        .bind(msg_id.as_str())
        .bind(auth.principal_id.as_str())
        .bind(trimmed)
        .execute(&mut *tx)
        .await?;

    let updated = load_message_view_conn(&mut *tx, msg_id).await?;
    let reaction_event = append_event(
        &mut tx,
        "reaction.removed",
        Some(&msg.channel_id),
        msg.thread_root_id.as_ref(),
        &auth.principal_id,
        json!({ "message_id": msg_id, "principal_id": auth.principal_id, "emoji": trimmed }),
        now,
    )
    .await?;
    let msg_event = append_event(
        &mut tx,
        "message.updated",
        Some(&updated.channel_id),
        updated.thread_root_id.as_ref(),
        &auth.principal_id,
        serde_json::to_value(&updated)
            .map_err(|e| AppError::Internal(format!("serialize message event: {e}")))?,
        now,
    )
    .await?;
    tx.commit().await?;
    state.hub.publish_event(reaction_event);
    state.hub.publish_event(msg_event);
    Ok(updated)
}

pub async fn svc_pin_message(
    state: &AppState,
    auth: &AuthPrincipal,
    msg_id: &MessageId,
) -> Result<(), AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let msg = load_message_view(&state.pool, msg_id).await?;
    if !can_access_channel(&state.pool, auth, &msg.channel_id).await? {
        return Err(AppError::Forbidden("no access to message channel".to_string()));
    }
    let now = now_millis();
    sqlx::query(
        "INSERT OR IGNORE INTO pins (channel_id, message_id, pinned_by, pinned_at)
         VALUES (?, ?, ?, ?)",
    )
    .bind(msg.channel_id.as_str())
    .bind(msg_id.as_str())
    .bind(auth.principal_id.as_str())
    .bind(now)
    .execute(&state.pool)
    .await?;
    Ok(())
}

pub async fn svc_unpin_message(
    state: &AppState,
    auth: &AuthPrincipal,
    msg_id: &MessageId,
) -> Result<(), AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let msg = load_message_view(&state.pool, msg_id).await?;
    if !can_access_channel(&state.pool, auth, &msg.channel_id).await? {
        return Err(AppError::Forbidden("no access to message channel".to_string()));
    }
    sqlx::query("DELETE FROM pins WHERE channel_id = ? AND message_id = ?")
        .bind(msg.channel_id.as_str())
        .bind(msg_id.as_str())
        .execute(&state.pool)
        .await?;
    Ok(())
}

pub async fn svc_list_pins(
    state: &AppState,
    auth: &AuthPrincipal,
    channel_ref: &str,
) -> Result<ListPinsResponse, AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;
    let channel_id = resolve_channel_id(state, channel_ref).await?;
    if !can_access_channel(&state.pool, auth, &channel_id).await? {
        return Err(AppError::Forbidden(format!(
            "no access to channel {channel_ref}"
        )));
    }

    let rows = sqlx::query(
        "SELECT
            m.id AS msg_id, m.channel_id, m.thread_root_id, m.client_nonce, m.body, m.blocks_json,
            m.reply_count, m.last_reply_at, m.edited_at, m.created_at AS msg_created_at,
            p.id AS author_id, p.kind AS author_kind, p.handle AS author_handle,
            p.display_name AS author_display_name, p.avatar_url AS author_avatar_url,
            p.bio AS author_bio, p.created_at AS author_created_at,
            ac.owner_human_id AS author_owner_human_id
         FROM pins pn
         JOIN messages m ON m.id = pn.message_id
         JOIN principals p ON p.id = m.author_id
         LEFT JOIN agent_configs ac ON ac.principal_id = p.id
         WHERE pn.channel_id = ? AND m.deleted_at IS NULL
         ORDER BY pn.pinned_at DESC",
    )
    .bind(channel_id.as_str())
    .fetch_all(&state.pool)
    .await?;

    let mut pins = Vec::with_capacity(rows.len());
    for row in rows {
        pins.push(message_view_from_row(&row)?);
    }
    attach_reactions(&state.pool, &mut pins).await?;
    Ok(ListPinsResponse { channel_id, pins })
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredPromptSchema {
    question: String,
    style: PromptStyle,
    options: Vec<PromptOption>,
    allow_comment: bool,
}

fn prompt_view_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<InteractivePromptView, AppError> {
    let id: PromptId = row
        .try_get::<String, _>("id")?
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid prompt id: {e}")))?;
    let message_id: MessageId = row
        .try_get::<String, _>("message_id")?
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid prompt message_id: {e}")))?;
    let channel_id: ChannelId = row
        .try_get::<String, _>("channel_id")?
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid prompt channel_id: {e}")))?;
    let thread_root_id: Option<MessageId> = row
        .try_get::<Option<String>, _>("thread_root_id")?
        .map(|s| s.parse())
        .transpose()
        .map_err(|e| AppError::Internal(format!("invalid thread_root_id: {e}")))?;
    let creator_id: PrincipalId = row
        .try_get::<String, _>("creator_id")?
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid creator_id: {e}")))?;
    let target_principal_id: Option<PrincipalId> = row
        .try_get::<Option<String>, _>("target_principal_id")?
        .map(|s| s.parse())
        .transpose()
        .map_err(|e| AppError::Internal(format!("invalid target_principal_id: {e}")))?;
    let status = match row.try_get::<String, _>("status")?.as_str() {
        "pending" => PromptStatus::Pending,
        "resolved" => PromptStatus::Resolved,
        "expired" => PromptStatus::Expired,
        "cancelled" => PromptStatus::Cancelled,
        other => return Err(AppError::Internal(format!("invalid prompt status: {other}"))),
    };
    let schema: StoredPromptSchema = serde_json::from_str(&row.try_get::<String, _>("schema_json")?)
        .map_err(|e| AppError::Internal(format!("invalid prompt schema_json: {e}")))?;
    let resolution: Option<PromptResolution> = row
        .try_get::<Option<String>, _>("response_json")?
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .map_err(|e| AppError::Internal(format!("invalid prompt response_json: {e}")))?;

    Ok(InteractivePromptView {
        id,
        message_id,
        channel_id,
        thread_root_id,
        creator_id,
        target_principal_id,
        status,
        question: schema.question,
        style: schema.style,
        options: schema.options,
        allow_comment: schema.allow_comment,
        resolution,
        created_at: row.try_get("created_at")?,
    })
}

pub async fn svc_create_prompt(
    state: &AppState,
    auth: &AuthPrincipal,
    req: CreatePromptRequest,
) -> Result<InteractivePromptView, AppError> {
    auth.require_scope(TokenScope::PromptsAsk)?;
    auth.require_scope(TokenScope::MessagesWrite)?;

    let channel_id = resolve_channel_id(state, &req.channel).await?;
    if !can_access_channel(&state.pool, auth, &channel_id).await? {
        return Err(AppError::Forbidden(format!(
            "no access to channel {}",
            req.channel
        )));
    }

    let target_principal_id = match req.target_principal.as_deref() {
        Some(t) if !t.trim().is_empty() => Some(resolve_principal_id(state, t).await?),
        _ => None,
    };

    let prompt_id = PromptId::new();
    let msg_id = MessageId::new();
    let now = now_millis();
    let expires_at = req.expires_in_secs.map(|s| now + (s as i64) * 1000);

    let block = MessageBlock::InteractivePrompt {
        prompt_id: prompt_id.clone(),
        question: req.question.clone(),
        style: req.style,
        options: req.options.clone(),
        allow_comment: req.allow_comment,
        target_principal_id: target_principal_id.clone(),
        resolution: None,
    };
    let blocks_json = serde_json::to_string(&vec![block])
        .map_err(|e| AppError::Internal(format!("serialize prompt block: {e}")))?;
    let schema_json = serde_json::to_string(&StoredPromptSchema {
        question: req.question.clone(),
        style: req.style,
        options: req.options.clone(),
        allow_comment: req.allow_comment,
    })
    .map_err(|e| AppError::Internal(format!("serialize prompt schema: {e}")))?;

    let mut tx = state.pool.begin().await?;

    if let Some(root_id) = &req.thread_root_id {
        let root_row = sqlx::query(
            "SELECT channel_id FROM messages WHERE id = ? AND deleted_at IS NULL",
        )
        .bind(root_id.as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("thread root not found: {root_id}")))?;
        let root_ch: String = root_row.try_get("channel_id")?;
        if root_ch != channel_id.as_str() {
            return Err(AppError::BadRequest(
                "thread_root_id belongs to a different channel".to_string(),
            ));
        }
    }

    sqlx::query(
        "INSERT INTO messages (id, channel_id, thread_root_id, author_id, body, blocks_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(msg_id.as_str())
    .bind(channel_id.as_str())
    .bind(req.thread_root_id.as_ref().map(MessageId::as_str))
    .bind(auth.principal_id.as_str())
    .bind(&req.question)
    .bind(&blocks_json)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    if let Some(root_id) = &req.thread_root_id {
        sqlx::query("UPDATE messages SET reply_count = reply_count + 1, last_reply_at = ? WHERE id = ?")
            .bind(now)
            .bind(root_id.as_str())
            .execute(&mut *tx)
            .await?;
    }

    sqlx::query(
        "INSERT INTO interactive_prompts
            (id, message_id, channel_id, thread_root_id, creator_id, target_principal_id, status, schema_json, expires_at, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 'pending', ?, ?, ?)",
    )
    .bind(prompt_id.as_str())
    .bind(msg_id.as_str())
    .bind(channel_id.as_str())
    .bind(req.thread_root_id.as_ref().map(MessageId::as_str))
    .bind(auth.principal_id.as_str())
    .bind(target_principal_id.as_ref().map(PrincipalId::as_str))
    .bind(&schema_json)
    .bind(expires_at)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let message = load_message_view_conn(&mut *tx, &msg_id).await?;
    let event = append_event(
        &mut tx,
        "message.created",
        Some(&channel_id),
        req.thread_root_id.as_ref(),
        &auth.principal_id,
        serde_json::to_value(&message)
            .map_err(|e| AppError::Internal(format!("serialize prompt message event: {e}")))?,
        now,
    )
    .await?;

    let row = sqlx::query("SELECT * FROM interactive_prompts WHERE id = ?")
        .bind(prompt_id.as_str())
        .fetch_one(&mut *tx)
        .await?;
    let view = prompt_view_from_row(&row)?;

    tx.commit().await?;
    state.hub.publish_event(event);
    Ok(view)
}

pub async fn svc_get_prompt(
    state: &AppState,
    auth: &AuthPrincipal,
    prompt_id: &PromptId,
) -> Result<InteractivePromptView, AppError> {
    auth.require_scope(TokenScope::MessagesRead)?;
    let row = sqlx::query("SELECT * FROM interactive_prompts WHERE id = ?")
        .bind(prompt_id.as_str())
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("prompt not found: {prompt_id}")))?;
    let view = prompt_view_from_row(&row)?;
    if !can_access_channel(&state.pool, auth, &view.channel_id).await? {
        return Err(AppError::Forbidden("no access to prompt channel".to_string()));
    }
    Ok(view)
}

pub async fn svc_resolve_prompt(
    state: &AppState,
    auth: &AuthPrincipal,
    prompt_id: &PromptId,
    req: ResolvePromptRequest,
) -> Result<InteractivePromptView, AppError> {
    if auth.kind != PrincipalKind::Human {
        return Err(AppError::Forbidden(
            "only human accounts can resolve interactive prompts".to_string(),
        ));
    }

    let mut tx = state.pool.begin().await?;
    let row = sqlx::query("SELECT * FROM interactive_prompts WHERE id = ?")
        .bind(prompt_id.as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("prompt not found: {prompt_id}")))?;

    let existing = prompt_view_from_row(&row)?;
    if !can_access_channel(&mut *tx, auth, &existing.channel_id).await? {
        return Err(AppError::Forbidden("no access to prompt channel".to_string()));
    }

    if let Some(target) = &existing.target_principal_id {
        if target != &auth.principal_id {
            return Err(AppError::Forbidden(format!(
                "prompt is owner-locked to {target}"
            )));
        }
    }

    if existing.status != PromptStatus::Pending {
        return Err(AppError::Conflict("prompt is already resolved".to_string()));
    }

    let now = now_millis();
    let resolution = PromptResolution {
        selected_options: req.selected_options,
        comment: req.comment,
        resolved_by: auth.principal_id.clone(),
        resolved_at: now,
    };
    let response_json = serde_json::to_string(&resolution)
        .map_err(|e| AppError::Internal(format!("serialize prompt resolution: {e}")))?;

    sqlx::query(
        "UPDATE interactive_prompts
         SET status = 'resolved', response_json = ?, resolved_by = ?, resolved_at = ?
         WHERE id = ?",
    )
    .bind(&response_json)
    .bind(auth.principal_id.as_str())
    .bind(now)
    .bind(prompt_id.as_str())
    .execute(&mut *tx)
    .await?;

    // Update the InteractivePrompt block on the host message
    let updated_block = MessageBlock::InteractivePrompt {
        prompt_id: existing.id.clone(),
        question: existing.question.clone(),
        style: existing.style,
        options: existing.options.clone(),
        allow_comment: existing.allow_comment,
        target_principal_id: existing.target_principal_id.clone(),
        resolution: Some(resolution.clone()),
    };
    let blocks_json = serde_json::to_string(&vec![updated_block])
        .map_err(|e| AppError::Internal(format!("serialize updated prompt block: {e}")))?;

    sqlx::query("UPDATE messages SET blocks_json = ?, edited_at = ? WHERE id = ?")
        .bind(&blocks_json)
        .bind(now)
        .bind(existing.message_id.as_str())
        .execute(&mut *tx)
        .await?;

    let updated_row = sqlx::query("SELECT * FROM interactive_prompts WHERE id = ?")
        .bind(prompt_id.as_str())
        .fetch_one(&mut *tx)
        .await?;
    let updated_prompt = prompt_view_from_row(&updated_row)?;

    let event = append_event(
        &mut tx,
        "prompt.resolved",
        Some(&updated_prompt.channel_id),
        updated_prompt.thread_root_id.as_ref(),
        &auth.principal_id,
        serde_json::to_value(&updated_prompt)
            .map_err(|e| AppError::Internal(format!("serialize prompt event: {e}")))?,
        now,
    )
    .await?;
    let seq = event.seq;

    tx.commit().await?;
    state.hub.publish_event(event);
    state.hub.publish_prompt_resolved(updated_prompt.clone());
    dispatch_prompt_resolved_wakeup(state, &updated_prompt, auth, seq).await?;

    Ok(updated_prompt)
}

pub async fn svc_ask_human_and_optionally_wait(
    state: &AppState,
    auth: &AuthPrincipal,
    req: CreatePromptRequest,
    wait: bool,
    timeout_secs: u64,
) -> Result<InteractivePromptView, AppError> {
    let mut rx = state.hub.subscribe();
    let prompt = svc_create_prompt(state, auth, req).await?;
    if !wait {
        return Ok(prompt);
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs.clamp(1, 300));
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                return svc_get_prompt(state, auth, &prompt.id).await;
            }
            item = rx.recv() => {
                if let Ok(HubItem::PromptResolved { prompt: resolved }) = item {
                    if resolved.id == prompt.id {
                        return Ok(resolved);
                    }
                }
            }
        }
    }
}

pub async fn svc_wait_events(
    state: &AppState,
    auth: &AuthPrincipal,
    query: WaitEventsQuery,
) -> Result<WaitEventsResponse, AppError> {
    auth.require_scope(TokenScope::EventsListen)?;

    let consumer = query.consumer_name.as_deref().unwrap_or("default");
    let after_seq = match query.after_seq {
        Some(s) => s,
        None => {
            let row = sqlx::query(
                "SELECT last_acked_seq FROM agent_cursors WHERE principal_id = ? AND consumer_name = ?",
            )
            .bind(auth.principal_id.as_str())
            .bind(consumer)
            .fetch_optional(&state.pool)
            .await?;
            row.map(|r| r.try_get::<i64, _>("last_acked_seq"))
                .transpose()?
                .unwrap_or(0)
        }
    };

    let mut rx = state.hub.subscribe();
    let pending = fetch_wake_events(state, &auth.principal_id, after_seq).await?;
    if !pending.is_empty() {
        let head_seq = current_head_seq(&state.pool).await?;
        return Ok(WaitEventsResponse {
            events: pending,
            head_seq,
            timed_out: false,
        });
    }

    let timeout_secs = query.timeout_secs.unwrap_or(45).clamp(1, 120) as u64;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);

    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                let head_seq = current_head_seq(&state.pool).await?;
                return Ok(WaitEventsResponse {
                    events: Vec::new(),
                    head_seq,
                    timed_out: true,
                });
            }
            item = rx.recv() => {
                if let Ok(HubItem::WakeTrigger { target_agent_id, trigger }) = item {
                    if target_agent_id == auth.principal_id && trigger.seq > after_seq {
                        let head_seq = current_head_seq(&state.pool).await?;
                        return Ok(WaitEventsResponse {
                            events: vec![trigger],
                            head_seq,
                            timed_out: false,
                        });
                    }
                }
            }
        }
    }
}

async fn fetch_wake_events(
    state: &AppState,
    agent_id: &PrincipalId,
    after_seq: i64,
) -> Result<Vec<WakeTrigger>, AppError> {
    let rows = sqlx::query(
        "SELECT trigger_json
         FROM agent_wake_events
         WHERE agent_principal_id = ? AND event_seq > ?
         ORDER BY event_seq ASC
         LIMIT 50",
    )
    .bind(agent_id.as_str())
    .bind(after_seq)
    .fetch_all(&state.pool)
    .await?;

    let mut triggers = Vec::with_capacity(rows.len());
    for row in rows {
        let raw: String = row.try_get("trigger_json")?;
        let trigger: WakeTrigger = serde_json::from_str(&raw)
            .map_err(|e| AppError::Internal(format!("invalid trigger_json: {e}")))?;
        triggers.push(trigger);
    }
    Ok(triggers)
}

pub async fn svc_ack_events(
    state: &AppState,
    auth: &AuthPrincipal,
    req: AckEventsRequest,
) -> Result<AckEventsResponse, AppError> {
    auth.require_scope(TokenScope::EventsListen)?;
    let consumer = req.consumer_name.as_deref().unwrap_or("default");
    let now = now_millis();

    sqlx::query(
        "INSERT INTO agent_cursors (principal_id, consumer_name, last_acked_seq, updated_at)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(principal_id, consumer_name)
         DO UPDATE SET last_acked_seq = MAX(last_acked_seq, excluded.last_acked_seq),
                       updated_at = excluded.updated_at",
    )
    .bind(auth.principal_id.as_str())
    .bind(consumer)
    .bind(req.up_to_seq)
    .bind(now)
    .execute(&state.pool)
    .await?;

    Ok(AckEventsResponse {
        last_acked_seq: req.up_to_seq,
    })
}
