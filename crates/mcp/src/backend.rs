use alting_protocol::{
    AckEventsRequest, AckEventsResponse, AgentConfigView, AgentInvokePolicy, AgentReadScope,
    ChannelId, ChannelView, CreateChannelRequest, CreatePromptRequest, InteractivePromptView,
    ListMessagesQuery, ListMessagesResponse, MessageId, MessageView, PrincipalView, SearchQuery,
    SearchResponse, SendMessageRequest, TokenScope, UpdateMessageRequest, WaitEventsQuery,
    WaitEventsResponse,
};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use thiserror::Error;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, McpError>> + Send + 'a>>;

#[derive(Debug, Error)]
pub enum McpError {
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("internal error: {0}")]
    Internal(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhoAmIInfo {
    pub principal: PrincipalView,
    pub scopes: Vec<TokenScope>,
    pub read_scope: Option<AgentReadScope>,
    pub invoke_policy: Option<AgentInvokePolicy>,
    pub workspace_name: String,
}

pub trait ChatBackend: Send + Sync {
    fn whoami(&self) -> BoxFuture<'_, WhoAmIInfo>;
    fn list_channels(&self) -> BoxFuture<'_, Vec<ChannelView>>;
    fn list_agents(&self) -> BoxFuture<'_, Vec<AgentConfigView>>;
    fn list_principals(&self) -> BoxFuture<'_, Vec<PrincipalView>>;
    fn open_dm(&self, target_principal: String) -> BoxFuture<'_, ChannelView>;
    fn create_channel(&self, req: CreateChannelRequest) -> BoxFuture<'_, ChannelView>;
    fn read_messages(
        &self,
        channel: String,
        query: ListMessagesQuery,
    ) -> BoxFuture<'_, ListMessagesResponse>;
    fn read_thread(
        &self,
        thread_root_id: MessageId,
        limit: Option<u32>,
    ) -> BoxFuture<'_, (MessageView, Vec<MessageView>)>;
    fn search_messages(&self, query: SearchQuery) -> BoxFuture<'_, SearchResponse>;
    fn send_message(
        &self,
        channel: String,
        req: SendMessageRequest,
    ) -> BoxFuture<'_, MessageView>;
    fn update_message(
        &self,
        message_id: MessageId,
        req: UpdateMessageRequest,
    ) -> BoxFuture<'_, MessageView>;
    fn delete_message(&self, message_id: MessageId) -> BoxFuture<'_, ()>;
    fn add_reaction(&self, message_id: MessageId, emoji: String) -> BoxFuture<'_, ()>;
    fn remove_reaction(&self, message_id: MessageId, emoji: String) -> BoxFuture<'_, ()>;
    fn pin_message(&self, message_id: MessageId) -> BoxFuture<'_, ()>;
    fn unpin_message(&self, message_id: MessageId) -> BoxFuture<'_, ()>;
    fn list_pins(&self, channel: String) -> BoxFuture<'_, (ChannelId, Vec<MessageView>)>;
    fn set_activity_status(
        &self,
        channel: String,
        thread_root_id: Option<MessageId>,
        status: Option<String>,
    ) -> BoxFuture<'_, ()>;
    fn ask_human(
        &self,
        req: CreatePromptRequest,
        wait: bool,
        timeout_secs: u64,
    ) -> BoxFuture<'_, InteractivePromptView>;
    fn wait_for_events(&self, query: WaitEventsQuery) -> BoxFuture<'_, WaitEventsResponse>;
    fn ack_events(&self, req: AckEventsRequest) -> BoxFuture<'_, AckEventsResponse>;
}
