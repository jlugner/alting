use crate::auth::AuthPrincipal;
use crate::db::{now_millis, parse_invoke_policy, parse_read_scope};
use crate::error::AppError;
use crate::AppState;
use alting_protocol::{
    AgentInvokePolicy, AgentReadScope, CallerTrustTier, ChannelId, InteractivePromptView,
    MessageId, MessageView, PrincipalId, PrincipalKind, WakeReason, WakeTrigger,
};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use sqlx::Row;
use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

pub fn extract_mentions(body: &str) -> HashSet<String> {
    let mut mentions = HashSet::new();
    let bytes = body.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'@' {
            let valid_prev = i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if valid_prev {
                let start = i + 1;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || bytes[end] == b'-'
                        || bytes[end] == b'_')
                {
                    end += 1;
                }
                if end > start {
                    mentions.insert(body[start..end].to_ascii_lowercase());
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }

    mentions
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

async fn consecutive_trailing_agent_turns(
    state: &AppState,
    channel_id: &ChannelId,
    thread_root_id: Option<&MessageId>,
) -> Result<i64, AppError> {
    let rows = match thread_root_id {
        Some(root_id) => {
            sqlx::query(
                "SELECT p.kind
                 FROM messages m
                 JOIN principals p ON p.id = m.author_id
                 WHERE m.channel_id = ? AND m.thread_root_id = ? AND m.deleted_at IS NULL
                 ORDER BY m.id DESC
                 LIMIT 25",
            )
            .bind(channel_id.as_str())
            .bind(root_id.as_str())
            .fetch_all(&state.pool)
            .await?
        }
        None => {
            sqlx::query(
                "SELECT p.kind
                 FROM messages m
                 JOIN principals p ON p.id = m.author_id
                 WHERE m.channel_id = ? AND m.thread_root_id IS NULL AND m.deleted_at IS NULL
                 ORDER BY m.id DESC
                 LIMIT 25",
            )
            .bind(channel_id.as_str())
            .fetch_all(&state.pool)
            .await?
        }
    };

    let mut count = 0;
    for row in rows {
        let kind: String = row.try_get("kind")?;
        if kind == "agent" {
            count += 1;
        } else {
            break;
        }
    }
    Ok(count)
}

async fn thread_participating_agents(
    state: &AppState,
    thread_root_id: &MessageId,
) -> Result<HashSet<String>, AppError> {
    let rows = sqlx::query(
        "SELECT DISTINCT m.author_id
         FROM messages m
         JOIN principals p ON p.id = m.author_id
         WHERE (m.id = ? OR m.thread_root_id = ?)
           AND m.deleted_at IS NULL
           AND p.kind = 'agent'",
    )
    .bind(thread_root_id.as_str())
    .bind(thread_root_id.as_str())
    .fetch_all(&state.pool)
    .await?;

    let mut set = HashSet::with_capacity(rows.len());
    for row in rows {
        set.insert(row.try_get::<String, _>("author_id")?);
    }
    Ok(set)
}

async fn compute_trust_tier(
    state: &AppState,
    agent_id: &str,
    owner_human_id: &str,
    caller: &alting_protocol::PrincipalView,
) -> Result<CallerTrustTier, AppError> {
    if caller.kind == PrincipalKind::Agent {
        return Ok(CallerTrustTier::Agent);
    }
    if caller.id.as_str() == owner_human_id {
        return Ok(CallerTrustTier::Owner);
    }
    let trusted = sqlx::query(
        "SELECT 1 FROM agent_trusted_callers
         WHERE agent_principal_id = ? AND caller_principal_id = ?",
    )
    .bind(agent_id)
    .bind(caller.id.as_str())
    .fetch_optional(&state.pool)
    .await?;

    if trusted.is_some() {
        Ok(CallerTrustTier::Trusted)
    } else {
        Ok(CallerTrustTier::Member)
    }
}

fn policy_allows(policy: AgentInvokePolicy, tier: CallerTrustTier) -> bool {
    match policy {
        AgentInvokePolicy::OwnerOnly => tier == CallerTrustTier::Owner,
        AgentInvokePolicy::Trusted => {
            matches!(tier, CallerTrustTier::Owner | CallerTrustTier::Trusted)
        }
        AgentInvokePolicy::Everyone => true,
    }
}

async fn persist_and_deliver_wake(
    state: &AppState,
    agent_id: &PrincipalId,
    webhook_url: Option<String>,
    webhook_secret: Option<String>,
    trigger: WakeTrigger,
) -> Result<(), AppError> {
    let trigger_json = serde_json::to_string(&trigger)
        .map_err(|e| AppError::Internal(format!("serialize wake trigger: {e}")))?;

    sqlx::query(
        "INSERT INTO agent_wake_events (agent_principal_id, event_seq, trigger_json, created_at)
         VALUES (?, ?, ?, ?)",
    )
    .bind(agent_id.as_str())
    .bind(trigger.seq)
    .bind(&trigger_json)
    .bind(now_millis())
    .execute(&state.pool)
    .await?;

    state.hub.publish_wake(agent_id.clone(), trigger);

    if let Some(url) = webhook_url.filter(|u| !u.trim().is_empty()) {
        let http = state.http.clone();
        tokio::spawn(async move {
            let mut req = http
                .post(&url)
                .timeout(Duration::from_secs(5))
                .header("Content-Type", "application/json")
                .header("X-Alting-Event", "wake.trigger");

            if let Some(secret) = webhook_secret.filter(|s| !s.is_empty()) {
                if let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) {
                    mac.update(trigger_json.as_bytes());
                    let alting_sig =
                        format!("sha256={}", hex_encode(&mac.finalize().into_bytes()));
                    req = req.header("X-Alting-Signature", alting_sig);
                    let t = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    let signed = format!("{t}.{trigger_json}");
                    if let Ok(mut hub_mac) = HmacSha256::new_from_slice(secret.as_bytes()) {
                        hub_mac.update(signed.as_bytes());
                        let hub_sig = format!(
                            "t={t},v1={}",
                            hex_encode(&hub_mac.finalize().into_bytes())
                        );
                        req = req.header("X-Hub-Signature-256", hub_sig);
                    }
                }
            }

            if let Err(err) = req.body(trigger_json).send().await {
                tracing::warn!(webhook_url = %url, error = %err, "failed to deliver outbound webhook");
            }
        });
    }

    Ok(())
}

pub async fn dispatch_message_wakeups(
    state: &AppState,
    msg: &MessageView,
    seq: i64,
) -> Result<(), AppError> {
    let ch_row = sqlx::query("SELECT kind, name FROM channels WHERE id = ?")
        .bind(msg.channel_id.as_str())
        .fetch_optional(&state.pool)
        .await?;
    let Some(ch_row) = ch_row else {
        return Ok(());
    };
    let channel_kind: String = ch_row.try_get("kind")?;
    let channel_name: Option<String> = ch_row.try_get("name")?;

    let mentions = extract_mentions(&msg.body);
    let consecutive_agent_turns = if msg.author.kind == PrincipalKind::Agent {
        consecutive_trailing_agent_turns(state, &msg.channel_id, msg.thread_root_id.as_ref())
            .await?
    } else {
        0
    };

    let thread_agents = match &msg.thread_root_id {
        Some(root_id) => thread_participating_agents(state, root_id).await?,
        None => HashSet::new(),
    };

    let agent_rows = sqlx::query(
        "SELECT
            p.id, p.handle,
            ac.owner_human_id, ac.read_scope, ac.invoke_policy, ac.thread_follow_mode,
            ac.webhook_url, ac.webhook_secret, ac.max_auto_turns,
            EXISTS(
                SELECT 1 FROM channel_members cm
                WHERE cm.channel_id = ? AND cm.principal_id = p.id
            ) AS is_member
         FROM principals p
         JOIN agent_configs ac ON ac.principal_id = p.id
         WHERE p.kind = 'agent' AND ac.is_active = 1 AND p.id != ?",
    )
    .bind(msg.channel_id.as_str())
    .bind(msg.author.id.as_str())
    .fetch_all(&state.pool)
    .await?;

    for row in agent_rows {
        let agent_id_str: String = row.try_get("id")?;
        let agent_id: PrincipalId = agent_id_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid agent id: {e}")))?;
        let handle: String = row.try_get("handle")?;
        let owner_human_id: String = row.try_get("owner_human_id")?;
        let read_scope = parse_read_scope(&row.try_get::<String, _>("read_scope")?)?;
        let invoke_policy = parse_invoke_policy(&row.try_get::<String, _>("invoke_policy")?)?;
        let thread_follow_mode: String = row.try_get("thread_follow_mode")?;
        let webhook_url: Option<String> = row.try_get("webhook_url")?;
        let webhook_secret: Option<String> = row.try_get("webhook_secret")?;
        let max_auto_turns: i64 = row.try_get("max_auto_turns")?;
        let is_member: i64 = row.try_get("is_member")?;

        let has_access = is_member == 1
            || (channel_kind == "public" && read_scope == AgentReadScope::AllPublic);
        if !has_access {
            continue;
        }

        let reason = if mentions.contains(&handle) {
            Some(WakeReason::Mention)
        } else if channel_kind == "dm" {
            Some(WakeReason::DirectMessage)
        } else if msg.thread_root_id.is_some()
            && thread_follow_mode == "all_replies_when_solo"
            && thread_agents.contains(agent_id.as_str())
            && thread_agents.len() == 1
        {
            Some(WakeReason::ThreadReply)
        } else {
            None
        };

        let Some(reason) = reason else {
            continue;
        };

        if msg.author.kind == PrincipalKind::Agent && consecutive_agent_turns > max_auto_turns {
            tracing::info!(
                agent = %handle,
                channel_id = %msg.channel_id,
                consecutive_agent_turns,
                max_auto_turns,
                "runaway loop guard suppressed agent wakeup"
            );
            continue;
        }

        let trust_tier =
            compute_trust_tier(state, agent_id.as_str(), &owner_human_id, &msg.author).await?;
        if !policy_allows(invoke_policy, trust_tier) {
            continue;
        }

        let trigger = WakeTrigger {
            seq,
            reason,
            caller_id: msg.author.id.clone(),
            caller_handle: msg.author.handle.clone(),
            caller_trust_tier: trust_tier,
            channel_id: msg.channel_id.clone(),
            channel_name: channel_name.clone(),
            thread_root_id: msg.thread_root_id.clone(),
            message: Some(msg.clone()),
            prompt_id: None,
            prompt_resolution: None,
        };

        persist_and_deliver_wake(state, &agent_id, webhook_url, webhook_secret, trigger).await?;
    }

    Ok(())
}

pub async fn dispatch_prompt_resolved_wakeup(
    state: &AppState,
    prompt: &InteractivePromptView,
    resolver: &AuthPrincipal,
    seq: i64,
) -> Result<(), AppError> {
    if !prompt.creator_id.is_agent() {
        return Ok(());
    }

    let row = sqlx::query(
        "SELECT ac.owner_human_id, ac.webhook_url, ac.webhook_secret, ac.is_active, c.name AS channel_name
         FROM agent_configs ac
         LEFT JOIN channels c ON c.id = ?
         WHERE ac.principal_id = ?",
    )
    .bind(prompt.channel_id.as_str())
    .bind(prompt.creator_id.as_str())
    .fetch_optional(&state.pool)
    .await?;

    let Some(row) = row else {
        return Ok(());
    };

    if row.try_get::<i64, _>("is_active")? != 1 {
        return Ok(());
    }

    let owner_human_id: String = row.try_get("owner_human_id")?;
    let webhook_url: Option<String> = row.try_get("webhook_url")?;
    let webhook_secret: Option<String> = row.try_get("webhook_secret")?;
    let channel_name: Option<String> = row.try_get("channel_name")?;

    let trust_tier = if resolver.principal_id.as_str() == owner_human_id {
        CallerTrustTier::Owner
    } else if resolver.kind == PrincipalKind::Agent {
        CallerTrustTier::Agent
    } else {
        CallerTrustTier::Member
    };

    let trigger = WakeTrigger {
        seq,
        reason: WakeReason::PromptResolved,
        caller_id: resolver.principal_id.clone(),
        caller_handle: resolver.handle.clone(),
        caller_trust_tier: trust_tier,
        channel_id: prompt.channel_id.clone(),
        channel_name,
        thread_root_id: prompt.thread_root_id.clone(),
        message: None,
        prompt_id: Some(prompt.id.clone()),
        prompt_resolution: prompt.resolution.clone(),
    };

    persist_and_deliver_wake(
        state,
        &prompt.creator_id,
        webhook_url,
        webhook_secret,
        trigger,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_handle_mentions_cleanly() {
        let mentions = extract_mentions("Hey @Friday and @grok-bot, cc email@example.com!");
        assert!(mentions.contains("friday"));
        assert!(mentions.contains("grok-bot"));
        assert!(!mentions.contains("example"));
    }
}
