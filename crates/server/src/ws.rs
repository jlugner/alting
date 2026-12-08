use crate::auth::{resolve_token, AuthPrincipal};
use crate::db::{authorized_channel_ids, can_access_channel, current_head_seq};
use crate::error::AppError;
use crate::hub::HubItem;
use crate::AppState;
use alting_protocol::{ChannelId, ClientFrame, EventEnvelope, MessageId, PrincipalId, ServerFrame};
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{State, WebSocketUpgrade};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use sqlx::Row;
use std::collections::HashSet;

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn send_frame(
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    frame: &ServerFrame,
) -> Result<(), ()> {
    let text = serde_json::to_string(frame).map_err(|_| ())?;
    sender.send(Message::Text(text.into())).await.map_err(|_| ())
}

async fn subscribe_then_head_seq(
    state: &AppState,
) -> Result<(tokio::sync::broadcast::Receiver<HubItem>, i64), AppError> {
    let rx = state.hub.subscribe();
    let head_seq = current_head_seq(&state.pool).await?;
    Ok((rx, head_seq))
}

async fn handle_socket(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();

    let (token, last_seq) = loop {
        let hello_msg = match receiver.next().await {
            Some(Ok(Message::Text(text))) => text,
            _ => return,
        };
        match classify_client_text(&hello_msg) {
            ClientText::Hello { token, last_seq } => break (token, last_seq),
            ClientText::Unknown => {
                tracing::debug!(frame = %hello_msg, "skipping unknown client frame");
            }
            ClientText::Frame(_) | ClientText::Invalid => {
                let _ = send_frame(
                    &mut sender,
                    &ServerFrame::Error {
                        code: "protocol_error".to_string(),
                        message: "expected hello frame first".to_string(),
                    },
                )
                .await;
                return;
            }
        }
    };

    let auth = match resolve_token(&state.pool, &token).await {
        Ok(auth) => auth,
        Err(err) => {
            let _ = send_frame(
                &mut sender,
                &ServerFrame::Error {
                    code: "unauthorized".to_string(),
                    message: err.to_string(),
                },
            )
            .await;
            return;
        }
    };

    let (mut rx, head_seq) = match subscribe_then_head_seq(&state).await {
        Ok(pair) => pair,
        Err(err) => {
            tracing::error!(error = %err, "failed to read head_seq");
            return;
        }
    };

    let mut authorized = match authorized_channel_ids(&state.pool, &auth).await {
        Ok(set) => set,
        Err(err) => {
            tracing::error!(error = %err, "failed to load authorized channels");
            return;
        }
    };

    let client_release = state
        .client_release
        .read()
        .ok()
        .and_then(|guard| guard.clone());

    if send_frame(
        &mut sender,
        &ServerFrame::Welcome {
            principal_id: auth.principal_id.clone(),
            head_seq,
            client_release,
        },
    )
    .await
    .is_err()
    {
        return;
    }

    if last_seq < head_seq {
        match replay_events(&state, &authorized, last_seq, head_seq).await {
            Ok(events) => {
                for event in events {
                    if send_frame(&mut sender, &ServerFrame::Event { event })
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
            Err(err) => {
                tracing::error!(error = %err, "failed to replay events");
                return;
            }
        }
    }

    if send_frame(&mut sender, &ServerFrame::CaughtUp { head_seq })
        .await
        .is_err()
    {
        return;
    }

    loop {
        tokio::select! {
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if !handle_client_frame(&state, &auth, &text, &mut sender).await {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(bytes))) => {
                        if sender.send(Message::Pong(bytes)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            hub_msg = rx.recv() => {
                match hub_msg {
                    Ok(HubItem::Durable(event)) => {
                        if event.seq <= head_seq {
                            continue;
                        }
                        if event.event_type == "channel.created" || event.event_type == "channel.member_joined" {
                            if let Ok(refreshed) = authorized_channel_ids(&state.pool, &auth).await {
                                authorized = refreshed;
                            }
                        }
                        if is_event_authorized(&event, &authorized)
                            && send_frame(&mut sender, &ServerFrame::Event { event }).await.is_err()
                        {
                            break;
                        }
                    }
                    Ok(HubItem::Activity { principal_id, channel_id, thread_root_id, status }) => {
                        if authorized.contains(channel_id.as_str())
                            && send_frame(
                                &mut sender,
                                &ServerFrame::Activity {
                                    principal_id,
                                    channel_id,
                                    thread_root_id,
                                    status,
                                },
                            ).await.is_err()
                        {
                            break;
                        }
                    }
                    Ok(HubItem::WakeTrigger { target_agent_id, trigger }) => {
                        if target_agent_id == auth.principal_id
                            && send_frame(&mut sender, &ServerFrame::WakeTrigger { trigger })
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                    Ok(HubItem::PromptResolved { .. }) => {}
                    Ok(HubItem::ClientRelease { tag }) => {
                        if send_frame(
                            &mut sender,
                            &ServerFrame::ClientReleaseAvailable { tag },
                        )
                        .await
                        .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(principal = %auth.principal_id, skipped, "ws subscriber lagged");
                        let current = current_head_seq(&state.pool).await.unwrap_or(head_seq);
                        let _ = send_frame(&mut sender, &ServerFrame::ResyncRequired { head_seq: current }).await;
                        break;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn handle_client_frame(
    state: &AppState,
    auth: &AuthPrincipal,
    text: &str,
    sender: &mut futures_util::stream::SplitSink<WebSocket, Message>,
) -> bool {
    let frame = match classify_client_text(text) {
        ClientText::Unknown => {
            tracing::debug!(frame = %text, "skipping unknown client frame");
            return true;
        }
        ClientText::Invalid => {
            return send_frame(
                sender,
                &ServerFrame::Error {
                    code: "bad_frame".to_string(),
                    message: "invalid client frame JSON".to_string(),
                },
            )
            .await
            .is_ok();
        }
        ClientText::Hello { .. } => return true,
        ClientText::Frame(frame) => frame,
    };

    match frame {
        ClientFrame::Ping => send_frame(sender, &ServerFrame::Pong).await.is_ok(),
        ClientFrame::SetActivity {
            channel_id,
            thread_root_id,
            status,
        } => {
            if matches!(can_access_channel(&state.pool, auth, &channel_id).await, Ok(true)) {
                state.hub.publish_activity(
                    auth.principal_id.clone(),
                    channel_id,
                    thread_root_id,
                    status,
                );
            }
            true
        }
        ClientFrame::Hello { .. } | ClientFrame::Unknown => true,
    }
}

enum ClientText {
    Hello { token: String, last_seq: i64 },
    Frame(ClientFrame),
    Unknown,
    Invalid,
}

fn classify_client_text(text: &str) -> ClientText {
    match serde_json::from_str::<ClientFrame>(text) {
        Ok(ClientFrame::Hello { token, last_seq }) => ClientText::Hello { token, last_seq },
        Ok(ClientFrame::Unknown) => ClientText::Unknown,
        Ok(frame) => ClientText::Frame(frame),
        Err(_) => ClientText::Invalid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_client_frame_is_skipped_and_invalid_json_is_not() {
        assert!(matches!(
            classify_client_text(r#"{"type":"from_the_future","n":1}"#),
            ClientText::Unknown
        ));
        assert!(matches!(
            classify_client_text(r#"{"type":"ping"}"#),
            ClientText::Frame(ClientFrame::Ping)
        ));
        assert!(matches!(
            classify_client_text("not json"),
            ClientText::Invalid
        ));
    }
}

fn is_event_authorized(event: &EventEnvelope, authorized: &HashSet<String>) -> bool {
    match &event.channel_id {
        Some(ch_id) => authorized.contains(ch_id.as_str()),
        None => true,
    }
}

async fn replay_events(
    state: &AppState,
    authorized: &HashSet<String>,
    after_seq: i64,
    up_to_seq: i64,
) -> Result<Vec<EventEnvelope>, AppError> {
    let rows = sqlx::query(
        "SELECT seq, event_type, channel_id, thread_root_id, actor_id, payload_json, created_at
         FROM events
         WHERE seq > ? AND seq <= ?
         ORDER BY seq ASC",
    )
    .bind(after_seq)
    .bind(up_to_seq)
    .fetch_all(&state.pool)
    .await?;

    let mut out = Vec::new();
    for row in rows {
        let channel_id_opt: Option<String> = row.try_get("channel_id")?;
        if let Some(ch_id) = &channel_id_opt {
            if !authorized.contains(ch_id) {
                continue;
            }
        }

        let channel_id: Option<ChannelId> = channel_id_opt
            .map(|s| s.parse())
            .transpose()
            .map_err(|e| AppError::Internal(format!("invalid event channel_id: {e}")))?;

        let thread_root_id: Option<MessageId> = row
            .try_get::<Option<String>, _>("thread_root_id")?
            .map(|s| s.parse())
            .transpose()
            .map_err(|e| AppError::Internal(format!("invalid event thread_root_id: {e}")))?;

        let actor_id: PrincipalId = row
            .try_get::<String, _>("actor_id")?
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid event actor_id: {e}")))?;

        let payload_json: String = row.try_get("payload_json")?;
        let payload: serde_json::Value = serde_json::from_str(&payload_json)
            .map_err(|e| AppError::Internal(format!("invalid event payload_json: {e}")))?;

        out.push(EventEnvelope {
            seq: row.try_get("seq")?,
            event_type: row.try_get("event_type")?,
            channel_id,
            thread_root_id,
            actor_id,
            payload,
            created_at: row.try_get("created_at")?,
        });
    }

    Ok(out)
}
