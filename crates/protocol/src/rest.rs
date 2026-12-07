use crate::ids::{AttachmentId, ChannelId, MessageId, PrincipalId};
use crate::models::{
    AgentConfigView, AgentInvokePolicy, AgentReadScope, ChannelKind, ChannelView,
    InteractivePromptView, InviteView, MessageBlock, MessageView, PrincipalView, PromptOption,
    PromptStyle, WakeTrigger,
};
use crate::scopes::TokenScope;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapOwnerRequest {
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterRequest {
    pub invite_code: String,
    pub username: String,
    pub password: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    pub token_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthResponse {
    pub principal: PrincipalView,
    pub token: String,
    pub scopes: Vec<TokenScope>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInviteRequest {
    pub max_uses: Option<i64>,
    pub expires_in_hours: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInviteResponse {
    pub invite: InviteView,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAgentRequest {
    pub handle: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub read_scope: AgentReadScope,
    #[serde(default)]
    pub invoke_policy: AgentInvokePolicy,
    pub trusted_callers: Option<Vec<PrincipalId>>,
    pub scopes: Option<Vec<TokenScope>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAgentResponse {
    pub agent: AgentConfigView,
    pub token: String,
    pub scopes: Vec<TokenScope>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListAgentsResponse {
    pub agents: Vec<AgentConfigView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateChannelRequest {
    pub name: String,
    pub kind: ChannelKind,
    pub topic: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenDmRequest {
    pub target_principal: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListPrincipalsResponse {
    pub principals: Vec<PrincipalView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListChannelsResponse {
    pub channels: Vec<ChannelView>,
    #[serde(default)]
    pub head_seq: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MarkReadResponse {
    pub channel_id: ChannelId,
    pub last_read_seq: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendMessageRequest {
    pub body: String,
    pub thread_root_id: Option<MessageId>,
    pub client_nonce: Option<String>,
    #[serde(default)]
    pub blocks: Vec<MessageBlock>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ListMessagesQuery {
    pub limit: Option<u32>,
    pub before: Option<MessageId>,
    pub thread_root_id: Option<MessageId>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListMessagesResponse {
    pub channel_id: ChannelId,
    pub messages: Vec<MessageView>,
    pub has_more: bool,
    pub next_cursor: Option<MessageId>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchQuery {
    pub q: String,
    pub channel_id: Option<ChannelId>,
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub message: MessageView,
    pub channel_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub seq: i64,
    pub event_type: String,
    pub channel_id: Option<ChannelId>,
    pub thread_root_id: Option<MessageId>,
    pub actor_id: PrincipalId,
    pub payload: serde_json::Value,
    pub created_at: i64,
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: Option<String>,
    pub bio: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub avatar_url: Option<Option<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentView {
    pub id: AttachmentId,
    pub channel_id: Option<ChannelId>,
    pub uploader_id: PrincipalId,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub url: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateAgentRequest {
    pub description: Option<String>,
    pub read_scope: Option<AgentReadScope>,
    pub invoke_policy: Option<AgentInvokePolicy>,
    pub trusted_callers: Option<Vec<PrincipalId>>,
    pub webhook_url: Option<Option<String>>,
    pub webhook_secret: Option<Option<String>>,
    pub max_auto_turns: Option<i64>,
    pub is_active: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub avatar_url: Option<Option<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateMessageRequest {
    pub body: Option<String>,
    pub blocks: Option<Vec<MessageBlock>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReactionRequest {
    pub emoji: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListPinsResponse {
    pub channel_id: ChannelId,
    pub pins: Vec<MessageView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreatePromptRequest {
    pub channel: String,
    pub thread_root_id: Option<MessageId>,
    pub question: String,
    #[serde(default = "default_prompt_style")]
    pub style: PromptStyle,
    #[serde(default)]
    pub options: Vec<PromptOption>,
    #[serde(default = "default_true")]
    pub allow_comment: bool,
    pub target_principal: Option<String>,
    pub expires_in_secs: Option<u64>,
}

fn default_prompt_style() -> PromptStyle {
    PromptStyle::Buttons
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvePromptRequest {
    #[serde(default)]
    pub selected_options: Vec<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WaitEventsQuery {
    pub after_seq: Option<i64>,
    pub consumer_name: Option<String>,
    pub timeout_secs: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaitEventsResponse {
    pub events: Vec<WakeTrigger>,
    pub head_seq: i64,
    pub timed_out: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AckEventsRequest {
    pub up_to_seq: i64,
    pub consumer_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AckEventsResponse {
    pub last_acked_seq: i64,
}

pub type CreatePromptResponse = InteractivePromptView;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadResponse {
    pub root_message: MessageView,
    pub replies: Vec<MessageView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetActivityRequest {
    pub thread_root_id: Option<MessageId>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseManifestView {
    pub version: String,
    pub notes: String,
    pub pub_date: i64,
    pub sha256: String,
    pub zip_url: String,
    pub dmg_url: Option<String>,
}
