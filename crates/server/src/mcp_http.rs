use crate::auth::AuthPrincipal;
use crate::error::AppError;
use crate::service;
use crate::AppState;
use alting_mcp::{BoxFuture, ChatBackend, JsonRpcRequest, McpError, McpServer, WhoAmIInfo};
use alting_protocol::{
    AckEventsRequest, AckEventsResponse, AgentConfigView, ChannelId, ChannelView,
    CreateChannelRequest, CreatePromptRequest, InteractivePromptView, ListMessagesQuery,
    ListMessagesResponse, MessageId, MessageView, PrincipalView, SearchQuery, SearchResponse,
    SendMessageRequest, UpdateMessageRequest, WaitEventsQuery, WaitEventsResponse,
};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::stream;
use std::convert::Infallible;
use std::time::Duration;
use ulid::Ulid;

fn map_err(err: AppError) -> McpError {
    match err {
        AppError::Unauthorized(m) => McpError::Unauthorized(m),
        AppError::Forbidden(m) => McpError::Forbidden(m),
        AppError::NotFound(m) => McpError::NotFound(m),
        AppError::BadRequest(m) | AppError::Conflict(m) | AppError::PayloadTooLarge(m) => {
            McpError::BadRequest(m)
        }
        AppError::Database(e) => McpError::Internal(e.to_string()),
        AppError::Internal(m) => McpError::Internal(m),
    }
}

pub struct InProcessBackend {
    pub state: AppState,
    pub auth: AuthPrincipal,
}

impl ChatBackend for InProcessBackend {
    fn whoami(&self) -> BoxFuture<'_, WhoAmIInfo> {
        Box::pin(async move {
            let principal = crate::db::load_principal_view(&self.state.pool, &self.auth.principal_id)
                .await
                .map_err(map_err)?;
            Ok(WhoAmIInfo {
                principal,
                scopes: self.auth.scopes.clone(),
                read_scope: self.auth.read_scope,
                invoke_policy: self.auth.invoke_policy,
                workspace_name: "alting".to_string(),
            })
        })
    }

    fn list_channels(&self) -> BoxFuture<'_, Vec<ChannelView>> {
        Box::pin(async move {
            service::svc_list_channels(&self.state, &self.auth)
                .await
                .map(|listed| listed.channels)
                .map_err(map_err)
        })
    }

    fn list_agents(&self) -> BoxFuture<'_, Vec<AgentConfigView>> {
        Box::pin(async move {
            service::svc_list_agents(&self.state, &self.auth)
                .await
                .map_err(map_err)
        })
    }

    fn list_principals(&self) -> BoxFuture<'_, Vec<PrincipalView>> {
        Box::pin(async move {
            service::svc_list_principals(&self.state, &self.auth)
                .await
                .map_err(map_err)
        })
    }

    fn open_dm(&self, target_principal: String) -> BoxFuture<'_, ChannelView> {
        Box::pin(async move {
            service::svc_open_dm(&self.state, &self.auth, &target_principal)
                .await
                .map_err(map_err)
        })
    }

    fn create_channel(&self, req: CreateChannelRequest) -> BoxFuture<'_, ChannelView> {
        Box::pin(async move {
            service::svc_create_channel(&self.state, &self.auth, req)
                .await
                .map_err(map_err)
        })
    }

    fn read_messages(
        &self,
        channel: String,
        query: ListMessagesQuery,
    ) -> BoxFuture<'_, ListMessagesResponse> {
        Box::pin(async move {
            service::svc_list_messages(&self.state, &self.auth, &channel, query)
                .await
                .map_err(map_err)
        })
    }

    fn read_thread(
        &self,
        thread_root_id: MessageId,
        limit: Option<u32>,
    ) -> BoxFuture<'_, (MessageView, Vec<MessageView>)> {
        Box::pin(async move {
            service::svc_read_thread(&self.state, &self.auth, &thread_root_id, limit)
                .await
                .map_err(map_err)
        })
    }

    fn search_messages(&self, query: SearchQuery) -> BoxFuture<'_, SearchResponse> {
        Box::pin(async move {
            service::svc_search_messages(&self.state, &self.auth, query)
                .await
                .map_err(map_err)
        })
    }

    fn send_message(
        &self,
        channel: String,
        req: SendMessageRequest,
    ) -> BoxFuture<'_, MessageView> {
        Box::pin(async move {
            service::svc_send_message(&self.state, &self.auth, &channel, req)
                .await
                .map_err(map_err)
        })
    }

    fn update_message(
        &self,
        message_id: MessageId,
        req: UpdateMessageRequest,
    ) -> BoxFuture<'_, MessageView> {
        Box::pin(async move {
            service::svc_update_message(&self.state, &self.auth, &message_id, req)
                .await
                .map_err(map_err)
        })
    }

    fn delete_message(&self, message_id: MessageId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            service::svc_delete_message(&self.state, &self.auth, &message_id)
                .await
                .map_err(map_err)
        })
    }

    fn add_reaction(&self, message_id: MessageId, emoji: String) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            service::svc_add_reaction(&self.state, &self.auth, &message_id, &emoji)
                .await
                .map(|_| ())
                .map_err(map_err)
        })
    }

    fn remove_reaction(&self, message_id: MessageId, emoji: String) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            service::svc_remove_reaction(&self.state, &self.auth, &message_id, &emoji)
                .await
                .map(|_| ())
                .map_err(map_err)
        })
    }

    fn pin_message(&self, message_id: MessageId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            service::svc_pin_message(&self.state, &self.auth, &message_id)
                .await
                .map_err(map_err)
        })
    }

    fn unpin_message(&self, message_id: MessageId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            service::svc_unpin_message(&self.state, &self.auth, &message_id)
                .await
                .map_err(map_err)
        })
    }

    fn list_pins(&self, channel: String) -> BoxFuture<'_, (ChannelId, Vec<MessageView>)> {
        Box::pin(async move {
            let res = service::svc_list_pins(&self.state, &self.auth, &channel)
                .await
                .map_err(map_err)?;
            Ok((res.channel_id, res.pins))
        })
    }

    fn set_activity_status(
        &self,
        channel: String,
        thread_root_id: Option<MessageId>,
        status: Option<String>,
    ) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let channel_id = service::resolve_channel_id(&self.state, &channel)
                .await
                .map_err(map_err)?;
            if !crate::db::can_access_channel(&self.state.pool, &self.auth, &channel_id)
                .await
                .map_err(map_err)?
            {
                return Err(McpError::Forbidden("no access to channel".to_string()));
            }
            self.state.hub.publish_activity(
                self.auth.principal_id.clone(),
                channel_id,
                thread_root_id,
                status,
            );
            Ok(())
        })
    }

    fn ask_human(
        &self,
        req: CreatePromptRequest,
        wait: bool,
        timeout_secs: u64,
    ) -> BoxFuture<'_, InteractivePromptView> {
        Box::pin(async move {
            service::svc_ask_human_and_optionally_wait(
                &self.state,
                &self.auth,
                req,
                wait,
                timeout_secs,
            )
            .await
            .map_err(map_err)
        })
    }

    fn wait_for_events(&self, query: WaitEventsQuery) -> BoxFuture<'_, WaitEventsResponse> {
        Box::pin(async move {
            service::svc_wait_events(&self.state, &self.auth, query)
                .await
                .map_err(map_err)
        })
    }

    fn ack_events(&self, req: AckEventsRequest) -> BoxFuture<'_, AckEventsResponse> {
        Box::pin(async move {
            service::svc_ack_events(&self.state, &self.auth, req)
                .await
                .map_err(map_err)
        })
    }
}

pub async fn mcp_post(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    headers: HeaderMap,
    Json(req): Json<JsonRpcRequest>,
) -> Response {
    let session_id = headers
        .get("Mcp-Session-Id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .unwrap_or_else(|| Ulid::new().to_string());

    let mcp = McpServer::new(InProcessBackend { state, auth });
    let mut resp_headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&session_id) {
        resp_headers.insert("Mcp-Session-Id", val);
    }

    match mcp.handle_request(req).await {
        Some(rpc_resp) => (StatusCode::OK, resp_headers, Json(rpc_resp)).into_response(),
        None => (StatusCode::ACCEPTED, resp_headers).into_response(),
    }
}

pub async fn mcp_get_sse(
    State(_state): State<AppState>,
    _auth: AuthPrincipal,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let stream = stream::pending::<Result<Event, Infallible>>();
    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

pub async fn mcp_delete(_auth: AuthPrincipal) -> StatusCode {
    StatusCode::NO_CONTENT
}
