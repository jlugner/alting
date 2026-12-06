use alting_core::{AltingClient, ClientError};
use alting_mcp::{BoxFuture, ChatBackend, JsonRpcRequest, McpError, McpServer, WhoAmIInfo};
use alting_protocol::{
    AckEventsRequest, AckEventsResponse, AgentConfigView, ChannelId, ChannelView,
    CreateChannelRequest, CreatePromptRequest, InteractivePromptView, ListMessagesQuery,
    ListMessagesResponse, MessageId, MessageView, PrincipalView, PromptStatus, SearchQuery,
    SearchResponse, SendMessageRequest, UpdateMessageRequest, WaitEventsQuery, WaitEventsResponse,
};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

fn map_client_err(err: ClientError) -> McpError {
    match err {
        ClientError::Api {
            status: 401,
            message,
            ..
        } => McpError::Unauthorized(message),
        ClientError::Api {
            status: 403,
            message,
            ..
        } => McpError::Forbidden(message),
        ClientError::Api {
            status: 404,
            message,
            ..
        } => McpError::NotFound(message),
        ClientError::Api {
            status: 400 | 409,
            message,
            ..
        } => McpError::BadRequest(message),
        other => McpError::Internal(other.to_string()),
    }
}

pub struct RemoteApiBackend {
    client: AltingClient,
}

impl RemoteApiBackend {
    pub fn new(client: AltingClient) -> Self {
        Self { client }
    }
}

impl ChatBackend for RemoteApiBackend {
    fn whoami(&self) -> BoxFuture<'_, WhoAmIInfo> {
        Box::pin(async move {
            let me = self.client.me().await.map_err(map_client_err)?;
            Ok(WhoAmIInfo {
                principal: me.principal,
                scopes: me.scopes,
                read_scope: None,
                invoke_policy: None,
                workspace_name: "alting".to_string(),
            })
        })
    }

    fn list_channels(&self) -> BoxFuture<'_, Vec<ChannelView>> {
        Box::pin(async move {
            let res = self.client.list_channels().await.map_err(map_client_err)?;
            Ok(res.channels)
        })
    }

    fn list_agents(&self) -> BoxFuture<'_, Vec<AgentConfigView>> {
        Box::pin(async move {
            let res = self.client.list_agents().await.map_err(map_client_err)?;
            Ok(res.agents)
        })
    }

    fn list_principals(&self) -> BoxFuture<'_, Vec<PrincipalView>> {
        Box::pin(async move {
            let res = self
                .client
                .list_principals()
                .await
                .map_err(map_client_err)?;
            Ok(res.principals)
        })
    }

    fn open_dm(&self, target_principal: String) -> BoxFuture<'_, ChannelView> {
        Box::pin(async move {
            self.client
                .open_dm(&target_principal)
                .await
                .map_err(map_client_err)
        })
    }

    fn create_channel(&self, req: CreateChannelRequest) -> BoxFuture<'_, ChannelView> {
        Box::pin(async move {
            self.client
                .create_channel(&req)
                .await
                .map_err(map_client_err)
        })
    }

    fn read_messages(
        &self,
        channel: String,
        query: ListMessagesQuery,
    ) -> BoxFuture<'_, ListMessagesResponse> {
        Box::pin(async move {
            self.client
                .list_messages(&channel, &query)
                .await
                .map_err(map_client_err)
        })
    }

    fn read_thread(
        &self,
        thread_root_id: MessageId,
        limit: Option<u32>,
    ) -> BoxFuture<'_, (MessageView, Vec<MessageView>)> {
        Box::pin(async move {
            let res = self
                .client
                .get_thread(&thread_root_id, limit)
                .await
                .map_err(map_client_err)?;
            Ok((res.root_message, res.replies))
        })
    }

    fn search_messages(&self, query: SearchQuery) -> BoxFuture<'_, SearchResponse> {
        Box::pin(async move {
            self.client
                .search_messages(&query)
                .await
                .map_err(map_client_err)
        })
    }

    fn send_message(
        &self,
        channel: String,
        req: SendMessageRequest,
    ) -> BoxFuture<'_, MessageView> {
        Box::pin(async move {
            self.client
                .send_message(&channel, &req)
                .await
                .map_err(map_client_err)
        })
    }

    fn update_message(
        &self,
        message_id: MessageId,
        req: UpdateMessageRequest,
    ) -> BoxFuture<'_, MessageView> {
        Box::pin(async move {
            self.client
                .update_message(&message_id, &req)
                .await
                .map_err(map_client_err)
        })
    }

    fn delete_message(&self, message_id: MessageId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.client
                .delete_message(&message_id)
                .await
                .map_err(map_client_err)
        })
    }

    fn add_reaction(&self, message_id: MessageId, emoji: String) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.client
                .add_reaction(&message_id, &emoji)
                .await
                .map(|_| ())
                .map_err(map_client_err)
        })
    }

    fn remove_reaction(&self, message_id: MessageId, emoji: String) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.client
                .remove_reaction(&message_id, &emoji)
                .await
                .map(|_| ())
                .map_err(map_client_err)
        })
    }

    fn pin_message(&self, message_id: MessageId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.client
                .pin_message(&message_id)
                .await
                .map_err(map_client_err)
        })
    }

    fn unpin_message(&self, message_id: MessageId) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.client
                .unpin_message(&message_id)
                .await
                .map_err(map_client_err)
        })
    }

    fn list_pins(&self, channel: String) -> BoxFuture<'_, (ChannelId, Vec<MessageView>)> {
        Box::pin(async move {
            let res = self
                .client
                .list_pins(&channel)
                .await
                .map_err(map_client_err)?;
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
            self.client
                .set_activity(&channel, thread_root_id, status)
                .await
                .map_err(map_client_err)
        })
    }

    fn ask_human(
        &self,
        req: CreatePromptRequest,
        wait: bool,
        timeout_secs: u64,
    ) -> BoxFuture<'_, InteractivePromptView> {
        Box::pin(async move {
            let mut prompt = self
                .client
                .create_prompt(&req)
                .await
                .map_err(map_client_err)?;
            if !wait {
                return Ok(prompt);
            }

            let deadline =
                tokio::time::Instant::now() + Duration::from_secs(timeout_secs.clamp(1, 300));
            while tokio::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(400)).await;
                prompt = self
                    .client
                    .get_prompt(&prompt.id)
                    .await
                    .map_err(map_client_err)?;
                if prompt.status != PromptStatus::Pending {
                    break;
                }
            }
            Ok(prompt)
        })
    }

    fn wait_for_events(&self, query: WaitEventsQuery) -> BoxFuture<'_, WaitEventsResponse> {
        Box::pin(async move {
            self.client
                .wait_events(&query)
                .await
                .map_err(map_client_err)
        })
    }

    fn ack_events(&self, req: AckEventsRequest) -> BoxFuture<'_, AckEventsResponse> {
        Box::pin(async move {
            self.client
                .ack_events(&req)
                .await
                .map_err(map_client_err)
        })
    }
}

pub async fn run_mcp_stdio(client: AltingClient) -> Result<(), Box<dyn std::error::Error>> {
    let server = McpServer::new(RemoteApiBackend::new(client));
    let stdin = tokio::io::stdin();
    let mut lines = BufReader::new(stdin).lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(err) => {
                let err_resp = alting_mcp::JsonRpcResponse::err(
                    serde_json::Value::Null,
                    -32700,
                    format!("parse error: {err}"),
                );
                let out = serde_json::to_string(&err_resp)?;
                stdout.write_all(out.as_bytes()).await?;
                stdout.write_all(b"\n").await?;
                stdout.flush().await?;
                continue;
            }
        };

        if let Some(resp) = server.handle_request(req).await {
            let out = serde_json::to_string(&resp)?;
            stdout.write_all(out.as_bytes()).await?;
            stdout.write_all(b"\n").await?;
            stdout.flush().await?;
        }
    }

    Ok(())
}
