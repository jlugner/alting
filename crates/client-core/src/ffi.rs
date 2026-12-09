use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use alting_protocol::{
    AgentConfigView, AgentInvokePolicy, AgentReadScope, AttachmentView, BootstrapOwnerRequest,
    ChannelId, ChannelKind, ChannelView, ChecklistItem, ChecklistStatus, ClientFrame,
    CreateAgentRequest, CreateAgentResponse, CreateChannelRequest, CreateInviteRequest,
    InteractivePromptView, ListMessagesQuery, LoginRequest, MessageBlock, MessageId, MessageView,
    PrincipalId, PrincipalKind, PrincipalView, PromptId, PromptOption, PromptResolution,
    PromptStyle, ReactionGroup, RegisterRequest, ResolvePromptRequest, SearchHit, SearchQuery,
    SendMessageRequest, ServerFrame, TokenScope, ToolTraceStep, TraceStatus, UpdateAgentRequest,
    UpdateMessageRequest, UpdateProfileRequest,
};
use tokio::runtime::Runtime;
use tokio::sync::watch;

use crate::cache::LocalCache;
use crate::client::{AltingClient, ClientError, WsSender};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WsTimings {
    pub connect_timeout: Duration,
    pub ping_interval: Duration,
    pub idle_timeout: Duration,
    pub send_timeout: Duration,
    pub backoff_base: Duration,
}

impl Default for WsTimings {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            ping_interval: Duration::from_secs(20),
            idle_timeout: Duration::from_secs(45),
            send_timeout: Duration::from_secs(10),
            backoff_base: Duration::from_millis(250),
        }
    }
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("network error: {message}")]
    Network { message: String },
    #[error("API error {status} ({code}): {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("invalid input: {message}")]
    InvalidInput { message: String },
    #[error("storage error: {message}")]
    Storage { message: String },
}

impl From<ClientError> for FfiError {
    fn from(err: ClientError) -> Self {
        match err {
            ClientError::InvalidUrl(url, message) => FfiError::InvalidInput {
                message: format!("invalid URL '{url}': {message}"),
            },
            ClientError::MissingToken => FfiError::InvalidInput {
                message: "missing auth token".to_string(),
            },
            ClientError::Api {
                status,
                code,
                message,
            } => FfiError::Api {
                status,
                code,
                message,
            },
            ClientError::Http(e) => FfiError::Network {
                message: e.to_string(),
            },
            ClientError::Ws(e) => FfiError::Network {
                message: e.to_string(),
            },
            ClientError::Json(e) => FfiError::Network {
                message: format!("JSON decode error: {e}"),
            },
        }
    }
}

impl From<sqlx::Error> for FfiError {
    fn from(err: sqlx::Error) -> Self {
        FfiError::Storage {
            message: err.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPrincipalKind {
    Human,
    Agent,
    System,
}

impl From<PrincipalKind> for FfiPrincipalKind {
    fn from(value: PrincipalKind) -> Self {
        match value {
            PrincipalKind::Human => Self::Human,
            PrincipalKind::Agent => Self::Agent,
            PrincipalKind::System => Self::System,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiAgentReadScope {
    AllPublic,
    InvitedOnly,
}

impl From<AgentReadScope> for FfiAgentReadScope {
    fn from(value: AgentReadScope) -> Self {
        match value {
            AgentReadScope::AllPublic => Self::AllPublic,
            AgentReadScope::InvitedOnly => Self::InvitedOnly,
        }
    }
}

impl From<FfiAgentReadScope> for AgentReadScope {
    fn from(value: FfiAgentReadScope) -> Self {
        match value {
            FfiAgentReadScope::AllPublic => Self::AllPublic,
            FfiAgentReadScope::InvitedOnly => Self::InvitedOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiAgentInvokePolicy {
    OwnerOnly,
    Trusted,
    Everyone,
}

impl From<AgentInvokePolicy> for FfiAgentInvokePolicy {
    fn from(value: AgentInvokePolicy) -> Self {
        match value {
            AgentInvokePolicy::OwnerOnly => Self::OwnerOnly,
            AgentInvokePolicy::Trusted => Self::Trusted,
            AgentInvokePolicy::Everyone => Self::Everyone,
        }
    }
}

impl From<FfiAgentInvokePolicy> for AgentInvokePolicy {
    fn from(value: FfiAgentInvokePolicy) -> Self {
        match value {
            FfiAgentInvokePolicy::OwnerOnly => Self::OwnerOnly,
            FfiAgentInvokePolicy::Trusted => Self::Trusted,
            FfiAgentInvokePolicy::Everyone => Self::Everyone,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiChannelKind {
    Public,
    Private,
    Dm,
    GroupDm,
}

impl From<ChannelKind> for FfiChannelKind {
    fn from(value: ChannelKind) -> Self {
        match value {
            ChannelKind::Public => Self::Public,
            ChannelKind::Private => Self::Private,
            ChannelKind::Dm => Self::Dm,
            ChannelKind::GroupDm => Self::GroupDm,
        }
    }
}

impl From<FfiChannelKind> for ChannelKind {
    fn from(value: FfiChannelKind) -> Self {
        match value {
            FfiChannelKind::Public => Self::Public,
            FfiChannelKind::Private => Self::Private,
            FfiChannelKind::Dm => Self::Dm,
            FfiChannelKind::GroupDm => Self::GroupDm,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiConnectionStatus {
    Connecting,
    Connected,
    Reconnecting,
    Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiTraceStatus {
    Running,
    Completed,
    Failed,
}

impl From<TraceStatus> for FfiTraceStatus {
    fn from(value: TraceStatus) -> Self {
        match value {
            TraceStatus::Running => Self::Running,
            TraceStatus::Completed => Self::Completed,
            TraceStatus::Failed => Self::Failed,
        }
    }
}

impl From<FfiTraceStatus> for TraceStatus {
    fn from(value: FfiTraceStatus) -> Self {
        match value {
            FfiTraceStatus::Running => Self::Running,
            FfiTraceStatus::Completed => Self::Completed,
            FfiTraceStatus::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiChecklistStatus {
    Pending,
    InProgress,
    Done,
    Failed,
}

impl From<ChecklistStatus> for FfiChecklistStatus {
    fn from(value: ChecklistStatus) -> Self {
        match value {
            ChecklistStatus::Pending => Self::Pending,
            ChecklistStatus::InProgress => Self::InProgress,
            ChecklistStatus::Done => Self::Done,
            ChecklistStatus::Failed => Self::Failed,
        }
    }
}

impl From<FfiChecklistStatus> for ChecklistStatus {
    fn from(value: FfiChecklistStatus) -> Self {
        match value {
            FfiChecklistStatus::Pending => Self::Pending,
            FfiChecklistStatus::InProgress => Self::InProgress,
            FfiChecklistStatus::Done => Self::Done,
            FfiChecklistStatus::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPromptStyle {
    Buttons,
    SingleSelect,
    MultiSelect,
    ApproveDeny,
}

impl From<PromptStyle> for FfiPromptStyle {
    fn from(value: PromptStyle) -> Self {
        match value {
            PromptStyle::Buttons => Self::Buttons,
            PromptStyle::SingleSelect => Self::SingleSelect,
            PromptStyle::MultiSelect => Self::MultiSelect,
            PromptStyle::ApproveDeny => Self::ApproveDeny,
        }
    }
}

impl From<FfiPromptStyle> for PromptStyle {
    fn from(value: FfiPromptStyle) -> Self {
        match value {
            FfiPromptStyle::Buttons => Self::Buttons,
            FfiPromptStyle::SingleSelect => Self::SingleSelect,
            FfiPromptStyle::MultiSelect => Self::MultiSelect,
            FfiPromptStyle::ApproveDeny => Self::ApproveDeny,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPrincipal {
    pub id: String,
    pub kind: FfiPrincipalKind,
    pub handle: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub bio: String,
    pub owner_human_id: Option<String>,
    pub created_at: i64,
}

impl From<PrincipalView> for FfiPrincipal {
    fn from(v: PrincipalView) -> Self {
        Self {
            id: v.id.to_string(),
            kind: v.kind.into(),
            handle: v.handle,
            display_name: v.display_name,
            avatar_url: v.avatar_url,
            bio: v.bio,
            owner_human_id: v.owner_human_id.map(|id| id.to_string()),
            created_at: v.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAuthSession {
    pub principal: FfiPrincipal,
    pub token: String,
    pub scopes: Vec<String>,
}

impl From<alting_protocol::AuthResponse> for FfiAuthSession {
    fn from(v: alting_protocol::AuthResponse) -> Self {
        Self {
            principal: v.principal.into(),
            token: v.token,
            scopes: v.scopes.into_iter().map(|s| s.as_str().to_string()).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAgentConfig {
    pub principal: FfiPrincipal,
    pub owner_human_id: String,
    pub description: String,
    pub read_scope: FfiAgentReadScope,
    pub invoke_policy: FfiAgentInvokePolicy,
    pub max_auto_turns: i64,
    pub is_active: bool,
}

impl From<AgentConfigView> for FfiAgentConfig {
    fn from(v: AgentConfigView) -> Self {
        Self {
            principal: v.principal.into(),
            owner_human_id: v.owner_human_id.to_string(),
            description: v.description,
            read_scope: v.read_scope.into(),
            invoke_policy: v.invoke_policy.into(),
            max_auto_turns: v.max_auto_turns,
            is_active: v.is_active,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiCreatedAgent {
    pub agent: FfiAgentConfig,
    pub token: String,
    pub scopes: Vec<String>,
}

impl From<CreateAgentResponse> for FfiCreatedAgent {
    fn from(v: CreateAgentResponse) -> Self {
        Self {
            agent: v.agent.into(),
            token: v.token,
            scopes: v.scopes.into_iter().map(|s| s.as_str().to_string()).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiAttachment {
    pub id: String,
    pub channel_id: Option<String>,
    pub uploader_id: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub url: String,
    pub created_at: i64,
}

impl From<AttachmentView> for FfiAttachment {
    fn from(v: AttachmentView) -> Self {
        Self {
            id: v.id.to_string(),
            channel_id: v.channel_id.map(|id| id.to_string()),
            uploader_id: v.uploader_id.to_string(),
            filename: v.filename,
            mime_type: v.mime_type,
            size_bytes: v.size_bytes,
            sha256: v.sha256,
            url: v.url,
            created_at: v.created_at,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct FfiUpdateAgentRequest {
    pub description: Option<String>,
    pub read_scope: Option<FfiAgentReadScope>,
    pub invoke_policy: Option<FfiAgentInvokePolicy>,
    pub trusted_callers: Option<Vec<String>>,
    pub max_auto_turns: Option<i64>,
    pub is_active: Option<bool>,
    pub avatar_url: Option<String>,
    pub clear_avatar: bool,
}

impl TryFrom<FfiUpdateAgentRequest> for UpdateAgentRequest {
    type Error = FfiError;

    fn try_from(req: FfiUpdateAgentRequest) -> Result<Self, Self::Error> {
        let trusted_callers = req
            .trusted_callers
            .map(|items| {
                items
                    .into_iter()
                    .map(|id| parse_id(&id))
                    .collect::<Result<Vec<PrincipalId>, _>>()
            })
            .transpose()?;
        let avatar_url = if req.clear_avatar {
            Some(None)
        } else {
            req.avatar_url.map(Some)
        };
        Ok(Self {
            description: req.description,
            read_scope: req.read_scope.map(Into::into),
            invoke_policy: req.invoke_policy.map(Into::into),
            trusted_callers,
            webhook_url: None,
            webhook_secret: None,
            max_auto_turns: req.max_auto_turns,
            is_active: req.is_active,
            avatar_url,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiChannel {
    pub id: String,
    pub kind: FfiChannelKind,
    pub name: Option<String>,
    pub topic: String,
    pub description: String,
    pub is_archived: bool,
    pub is_member: bool,
    pub created_by: String,
    pub created_at: i64,
}

impl From<ChannelView> for FfiChannel {
    fn from(v: ChannelView) -> Self {
        Self {
            id: v.id.to_string(),
            kind: v.kind.into(),
            name: v.name,
            topic: v.topic,
            description: v.description,
            is_archived: v.is_archived,
            is_member: v.is_member,
            created_by: v.created_by.to_string(),
            created_at: v.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiToolTraceStep {
    pub name: String,
    pub summary: String,
    pub duration_ms: Option<u64>,
    pub status: FfiTraceStatus,
}

impl From<ToolTraceStep> for FfiToolTraceStep {
    fn from(v: ToolTraceStep) -> Self {
        Self {
            name: v.name,
            summary: v.summary,
            duration_ms: v.duration_ms,
            status: v.status.into(),
        }
    }
}

impl From<FfiToolTraceStep> for ToolTraceStep {
    fn from(v: FfiToolTraceStep) -> Self {
        Self {
            name: v.name,
            summary: v.summary,
            duration_ms: v.duration_ms,
            status: v.status.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiChecklistItem {
    pub id: String,
    pub label: String,
    pub status: FfiChecklistStatus,
}

impl From<ChecklistItem> for FfiChecklistItem {
    fn from(v: ChecklistItem) -> Self {
        Self {
            id: v.id,
            label: v.label,
            status: v.status.into(),
        }
    }
}

impl From<FfiChecklistItem> for ChecklistItem {
    fn from(v: FfiChecklistItem) -> Self {
        Self {
            id: v.id,
            label: v.label,
            status: v.status.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPromptOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub style: Option<String>,
}

impl From<PromptOption> for FfiPromptOption {
    fn from(v: PromptOption) -> Self {
        Self {
            id: v.id,
            label: v.label,
            description: v.description,
            style: v.style,
        }
    }
}

impl From<FfiPromptOption> for PromptOption {
    fn from(v: FfiPromptOption) -> Self {
        Self {
            id: v.id,
            label: v.label,
            description: v.description,
            style: v.style,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPromptResolution {
    pub selected_options: Vec<String>,
    pub comment: Option<String>,
    pub resolved_by: String,
    pub resolved_at: i64,
}

impl From<PromptResolution> for FfiPromptResolution {
    fn from(v: PromptResolution) -> Self {
        Self {
            selected_options: v.selected_options,
            comment: v.comment,
            resolved_by: v.resolved_by.to_string(),
            resolved_at: v.resolved_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMessageBlock {
    ToolTrace {
        title: String,
        status: FfiTraceStatus,
        steps: Vec<FfiToolTraceStep>,
    },
    CodeArtifact {
        title: Option<String>,
        path: Option<String>,
        language: Option<String>,
        content: String,
        is_diff: bool,
        line_start: Option<u32>,
    },
    TaskChecklist {
        title: Option<String>,
        steps: Vec<FfiChecklistItem>,
    },
    InteractivePrompt {
        prompt_id: String,
        question: String,
        style: FfiPromptStyle,
        options: Vec<FfiPromptOption>,
        allow_comment: bool,
        target_principal_id: Option<String>,
        resolution: Option<FfiPromptResolution>,
    },
    AttachmentRef {
        attachment_id: String,
        filename: String,
        mime_type: String,
        size_bytes: u64,
    },
}

impl From<MessageBlock> for FfiMessageBlock {
    fn from(block: MessageBlock) -> Self {
        match block {
            MessageBlock::ToolTrace {
                title,
                status,
                steps,
            } => Self::ToolTrace {
                title,
                status: status.into(),
                steps: steps.into_iter().map(Into::into).collect(),
            },
            MessageBlock::CodeArtifact {
                title,
                path,
                language,
                content,
                is_diff,
                line_start,
            } => Self::CodeArtifact {
                title,
                path,
                language,
                content,
                is_diff,
                line_start,
            },
            MessageBlock::TaskChecklist { title, steps } => Self::TaskChecklist {
                title,
                steps: steps.into_iter().map(Into::into).collect(),
            },
            MessageBlock::InteractivePrompt {
                prompt_id,
                question,
                style,
                options,
                allow_comment,
                target_principal_id,
                resolution,
            } => Self::InteractivePrompt {
                prompt_id: prompt_id.to_string(),
                question,
                style: style.into(),
                options: options.into_iter().map(Into::into).collect(),
                allow_comment,
                target_principal_id: target_principal_id.map(|id| id.to_string()),
                resolution: resolution.map(Into::into),
            },
            MessageBlock::AttachmentRef {
                attachment_id,
                filename,
                mime_type,
                size_bytes,
            } => Self::AttachmentRef {
                attachment_id: attachment_id.to_string(),
                filename,
                mime_type,
                size_bytes,
            },
        }
    }
}

impl TryFrom<FfiMessageBlock> for MessageBlock {
    type Error = FfiError;

    fn try_from(block: FfiMessageBlock) -> Result<Self, Self::Error> {
        match block {
            FfiMessageBlock::ToolTrace {
                title,
                status,
                steps,
            } => Ok(Self::ToolTrace {
                title,
                status: status.into(),
                steps: steps.into_iter().map(Into::into).collect(),
            }),
            FfiMessageBlock::CodeArtifact {
                title,
                path,
                language,
                content,
                is_diff,
                line_start,
            } => Ok(Self::CodeArtifact {
                title,
                path,
                language,
                content,
                is_diff,
                line_start,
            }),
            FfiMessageBlock::TaskChecklist { title, steps } => Ok(Self::TaskChecklist {
                title,
                steps: steps.into_iter().map(Into::into).collect(),
            }),
            FfiMessageBlock::InteractivePrompt {
                prompt_id,
                question,
                style,
                options,
                allow_comment,
                target_principal_id,
                resolution,
            } => Ok(Self::InteractivePrompt {
                prompt_id: parse_id(&prompt_id)?,
                question,
                style: style.into(),
                options: options.into_iter().map(Into::into).collect(),
                allow_comment,
                target_principal_id: target_principal_id
                    .map(|id| parse_id(&id))
                    .transpose()?,
                resolution: resolution
                    .map(|r| {
                        Ok::<PromptResolution, FfiError>(PromptResolution {
                            selected_options: r.selected_options,
                            comment: r.comment,
                            resolved_by: parse_id(&r.resolved_by)?,
                            resolved_at: r.resolved_at,
                        })
                    })
                    .transpose()?,
            }),
            FfiMessageBlock::AttachmentRef {
                attachment_id,
                filename,
                mime_type,
                size_bytes,
            } => Ok(Self::AttachmentRef {
                attachment_id: parse_id(&attachment_id)?,
                filename,
                mime_type,
                size_bytes,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiReactionGroup {
    pub emoji: String,
    pub count: u32,
    pub principal_ids: Vec<String>,
}

impl From<ReactionGroup> for FfiReactionGroup {
    fn from(v: ReactionGroup) -> Self {
        Self {
            emoji: v.emoji,
            count: v.count,
            principal_ids: v.principal_ids.into_iter().map(|id| id.to_string()).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMessage {
    pub id: String,
    pub channel_id: String,
    pub thread_root_id: Option<String>,
    pub author: FfiPrincipal,
    pub client_nonce: Option<String>,
    pub body: String,
    pub blocks: Vec<FfiMessageBlock>,
    pub reactions: Vec<FfiReactionGroup>,
    pub reply_count: i64,
    pub last_reply_at: Option<i64>,
    pub edited_at: Option<i64>,
    pub created_at: i64,
}

impl From<MessageView> for FfiMessage {
    fn from(v: MessageView) -> Self {
        Self {
            id: v.id.to_string(),
            channel_id: v.channel_id.to_string(),
            thread_root_id: v.thread_root_id.map(|id| id.to_string()),
            author: v.author.into(),
            client_nonce: v.client_nonce,
            body: v.body,
            blocks: v.blocks.into_iter().map(Into::into).collect(),
            reactions: v.reactions.into_iter().map(Into::into).collect(),
            reply_count: v.reply_count,
            last_reply_at: v.last_reply_at,
            edited_at: v.edited_at,
            created_at: v.created_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiThreadView {
    pub root_message: FfiMessage,
    pub replies: Vec<FfiMessage>,
}

impl From<alting_protocol::ThreadResponse> for FfiThreadView {
    fn from(v: alting_protocol::ThreadResponse) -> Self {
        Self {
            root_message: v.root_message.into(),
            replies: v.replies.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiSearchHit {
    pub message: FfiMessage,
    pub channel_name: Option<String>,
}

impl From<SearchHit> for FfiSearchHit {
    fn from(v: SearchHit) -> Self {
        Self {
            message: v.message.into(),
            channel_name: v.channel_name,
        }
    }
}

#[uniffi::export(with_foreign)]
pub trait FfiSessionListener: Send + Sync {
    fn on_connection_status(&self, status: FfiConnectionStatus);
    fn on_resync_directory(&self);
    fn on_message_upserted(&self, message: FfiMessage);
    fn on_message_deleted(&self, channel_id: String, message_id: String);
    fn on_channel_created_or_updated(&self, channel: FfiChannel);
    fn on_activity(
        &self,
        principal_id: String,
        channel_id: String,
        thread_root_id: Option<String>,
        status: Option<String>,
    );
    fn on_prompt_resolved(
        &self,
        prompt_id: String,
        channel_id: String,
        message_id: String,
        resolution: FfiPromptResolution,
    );
}

struct OwnedRuntime(Option<Runtime>);

impl OwnedRuntime {
    fn new() -> Result<Self, FfiError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| FfiError::Network {
                message: format!("failed to build tokio runtime: {e}"),
            })?;
        Ok(Self(Some(rt)))
    }

    fn spawn<F>(&self, future: F) -> tokio::task::JoinHandle<F::Output>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.0
            .as_ref()
            .expect("runtime alive until drop")
            .spawn(future)
    }
}

impl Drop for OwnedRuntime {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            if tokio::runtime::Handle::try_current().is_ok() {
                rt.shutdown_background();
            } else {
                drop(rt);
            }
        }
    }
}

#[derive(uniffi::Object)]
pub struct FfiClientEngine {
    rt: Arc<OwnedRuntime>,
    data_dir: String,
}

#[uniffi::export]
impl FfiClientEngine {
    #[uniffi::constructor]
    pub fn new(data_dir: String) -> Result<Arc<Self>, FfiError> {
        std::fs::create_dir_all(&data_dir).map_err(|e| FfiError::Storage {
            message: format!("failed to create data_dir '{data_dir}': {e}"),
        })?;
        let rt = OwnedRuntime::new()?;
        Ok(Arc::new(Self {
            rt: Arc::new(rt),
            data_dir,
        }))
    }

    pub async fn bootstrap_owner(
        &self,
        server_url: String,
        username: String,
        password: String,
        display_name: Option<String>,
        email: Option<String>,
    ) -> Result<FfiAuthSession, FfiError> {
        run_on_runtime(&self.rt, async move {
            let client = AltingClient::new(&server_url, None)?;
            let resp = client
                .bootstrap_owner(&BootstrapOwnerRequest {
                    username,
                    password,
                    display_name,
                    email,
                })
                .await?;
            Ok(resp.into())
        })
        .await
    }

    pub async fn register(
        &self,
        server_url: String,
        invite_code: String,
        username: String,
        password: String,
        display_name: Option<String>,
        email: Option<String>,
    ) -> Result<FfiAuthSession, FfiError> {
        run_on_runtime(&self.rt, async move {
            let client = AltingClient::new(&server_url, None)?;
            let resp = client
                .register(&RegisterRequest {
                    invite_code,
                    username,
                    password,
                    display_name,
                    email,
                })
                .await?;
            Ok(resp.into())
        })
        .await
    }

    pub async fn login(
        &self,
        server_url: String,
        username: String,
        password: String,
        token_name: Option<String>,
    ) -> Result<FfiAuthSession, FfiError> {
        run_on_runtime(&self.rt, async move {
            let client = AltingClient::new(&server_url, None)?;
            let resp = client
                .login(&LoginRequest {
                    username,
                    password,
                    token_name,
                })
                .await?;
            Ok(resp.into())
        })
        .await
    }

    pub async fn connect_session(
        &self,
        server_url: String,
        token: String,
        listener: Arc<dyn FfiSessionListener>,
    ) -> Result<Arc<FfiWorkspaceSession>, FfiError> {
        self.connect_session_with_timings(server_url, token, listener, WsTimings::default())
            .await
    }
}

impl FfiClientEngine {
    pub async fn connect_session_with_timings(
        &self,
        server_url: String,
        token: String,
        listener: Arc<dyn FfiSessionListener>,
        timings: WsTimings,
    ) -> Result<Arc<FfiWorkspaceSession>, FfiError> {
        let rt = Arc::clone(&self.rt);
        let data_dir = self.data_dir.clone();
        run_on_runtime(&self.rt, async move {
            let client = AltingClient::new(&server_url, Some(token))?;
            tokio::fs::create_dir_all(&data_dir)
                .await
                .map_err(|e| FfiError::Storage {
                    message: format!("failed to ensure data_dir '{data_dir}': {e}"),
                })?;

            let db_path = workspace_db_path(&data_dir, &server_url);
            let db_str = db_path.to_str().ok_or_else(|| FfiError::Storage {
                message: "invalid UTF-8 in database path".to_string(),
            })?;
            let cache = LocalCache::open(db_str).await?;

            let (shutdown_tx, shutdown_rx) = watch::channel(false);
            let (reconnect_tx, reconnect_rx) = watch::channel(());
            rt.spawn(run_ws_sync_loop(
                client.clone(),
                cache.clone(),
                listener,
                shutdown_rx,
                reconnect_rx,
                timings,
            ));

            Ok(Arc::new(FfiWorkspaceSession {
                rt,
                client,
                shutdown_tx,
                reconnect_tx,
            }))
        })
        .await
    }
}

#[derive(uniffi::Object)]
pub struct FfiWorkspaceSession {
    rt: Arc<OwnedRuntime>,
    client: AltingClient,
    shutdown_tx: watch::Sender<bool>,
    reconnect_tx: watch::Sender<()>,
}

impl Drop for FfiWorkspaceSession {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

#[uniffi::export]
impl FfiWorkspaceSession {
    pub fn disconnect(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    pub fn reconnect_now(&self) {
        self.reconnect_tx.send_replace(());
    }

    pub async fn me(&self) -> Result<FfiPrincipal, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let resp = client.me().await?;
            Ok(resp.principal.into())
        })
        .await
    }

    pub async fn update_my_profile(
        &self,
        display_name: Option<String>,
        bio: Option<String>,
        avatar_url: Option<String>,
        clear_avatar: bool,
    ) -> Result<FfiPrincipal, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let avatar_update = if clear_avatar {
                Some(None)
            } else {
                avatar_url.map(Some)
            };
            let principal = client
                .update_my_profile(&UpdateProfileRequest {
                    display_name,
                    bio,
                    avatar_url: avatar_update,
                })
                .await?;
            Ok(principal.into())
        })
        .await
    }

    pub async fn upload_attachment(
        &self,
        filename: String,
        mime_type: String,
        data: Vec<u8>,
        channel_id: Option<String>,
        purpose: String,
    ) -> Result<FfiAttachment, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let att = client
                .upload_attachment(&filename, &mime_type, data, channel_id.as_deref(), &purpose)
                .await?;
            Ok(att.into())
        })
        .await
    }

    pub async fn download_attachment(&self, attachment_id: String) -> Result<Vec<u8>, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let bytes = client.download_attachment(&attachment_id).await?;
            Ok(bytes)
        })
        .await
    }

    pub async fn list_channels(&self) -> Result<Vec<FfiChannel>, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let resp = client.list_channels().await?;
            Ok(resp.channels.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn list_principals(&self) -> Result<Vec<FfiPrincipal>, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let resp = client.list_principals().await?;
            Ok(resp.principals.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn open_dm(&self, target_principal: String) -> Result<FfiChannel, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let ch = client.open_dm(&target_principal).await?;
            Ok(ch.into())
        })
        .await
    }

    pub async fn create_channel(
        &self,
        name: String,
        kind: FfiChannelKind,
        topic: Option<String>,
        description: Option<String>,
    ) -> Result<FfiChannel, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let ch = client
                .create_channel(&CreateChannelRequest {
                    name,
                    kind: kind.into(),
                    topic,
                    description,
                })
                .await?;
            Ok(ch.into())
        })
        .await
    }

    pub async fn join_channel(&self, channel_ref: String) -> Result<FfiChannel, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let ch = client.join_channel(&channel_ref).await?;
            Ok(ch.into())
        })
        .await
    }

    pub async fn invite_member(
        &self,
        channel_ref: String,
        principal_id: String,
    ) -> Result<(), FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let pid: PrincipalId = parse_id(&principal_id)?;
            client.invite_member(&channel_ref, &pid).await?;
            Ok(())
        })
        .await
    }

    pub async fn list_messages(
        &self,
        channel_ref: String,
        limit: Option<u32>,
        before: Option<String>,
        thread_root_id: Option<String>,
    ) -> Result<Vec<FfiMessage>, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let before_id: Option<MessageId> = before.map(|id| parse_id(&id)).transpose()?;
            let root_id: Option<MessageId> = thread_root_id.map(|id| parse_id(&id)).transpose()?;
            let resp = client
                .list_messages(
                    &channel_ref,
                    &ListMessagesQuery {
                        limit,
                        before: before_id,
                        thread_root_id: root_id,
                    },
                )
                .await?;
            Ok(resp.messages.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn get_thread(
        &self,
        root_id: String,
        limit: Option<u32>,
    ) -> Result<FfiThreadView, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let id: MessageId = parse_id(&root_id)?;
            let resp = client.get_thread(&id, limit).await?;
            Ok(resp.into())
        })
        .await
    }

    #[uniffi::method(default(blocks = []))]
    pub async fn send_message(
        &self,
        channel_ref: String,
        body: String,
        thread_root_id: Option<String>,
        client_nonce: Option<String>,
        blocks: Vec<FfiMessageBlock>,
    ) -> Result<FfiMessage, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let root_id: Option<MessageId> = thread_root_id.map(|id| parse_id(&id)).transpose()?;
            let proto_blocks: Vec<MessageBlock> = blocks
                .into_iter()
                .map(MessageBlock::try_from)
                .collect::<Result<Vec<_>, _>>()?;
            let msg = client
                .send_message(
                    &channel_ref,
                    &SendMessageRequest {
                        body,
                        thread_root_id: root_id,
                        client_nonce,
                        blocks: proto_blocks,
                    },
                )
                .await?;
            Ok(msg.into())
        })
        .await
    }

    pub async fn send_message_with_blocks(
        &self,
        channel_ref: String,
        body: String,
        thread_root_id: Option<String>,
        blocks: Vec<FfiMessageBlock>,
        client_nonce: Option<String>,
    ) -> Result<FfiMessage, FfiError> {
        self.send_message(channel_ref, body, thread_root_id, client_nonce, blocks)
            .await
    }

    pub async fn update_message(
        &self,
        message_id: String,
        body: Option<String>,
        blocks: Option<Vec<FfiMessageBlock>>,
    ) -> Result<FfiMessage, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let id: MessageId = parse_id(&message_id)?;
            let proto_blocks = blocks
                .map(|items| {
                    items
                        .into_iter()
                        .map(MessageBlock::try_from)
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?;
            let msg = client
                .update_message(
                    &id,
                    &UpdateMessageRequest {
                        body,
                        blocks: proto_blocks,
                    },
                )
                .await?;
            Ok(msg.into())
        })
        .await
    }

    pub async fn delete_message(&self, message_id: String) -> Result<(), FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let id: MessageId = parse_id(&message_id)?;
            client.delete_message(&id).await?;
            Ok(())
        })
        .await
    }

    pub async fn list_pins(&self, channel_ref: String) -> Result<Vec<FfiMessage>, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let resp = client.list_pins(&channel_ref).await?;
            Ok(resp.pins.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn pin_message(&self, message_id: String) -> Result<(), FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let id: MessageId = parse_id(&message_id)?;
            client.pin_message(&id).await?;
            Ok(())
        })
        .await
    }

    pub async fn unpin_message(&self, message_id: String) -> Result<(), FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let id: MessageId = parse_id(&message_id)?;
            client.unpin_message(&id).await?;
            Ok(())
        })
        .await
    }

    pub async fn add_reaction(&self, message_id: String, emoji: String) -> Result<(), FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let id: MessageId = parse_id(&message_id)?;
            let _ = client.add_reaction(&id, &emoji).await?;
            Ok(())
        })
        .await
    }

    pub async fn remove_reaction(
        &self,
        message_id: String,
        emoji: String,
    ) -> Result<(), FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let id: MessageId = parse_id(&message_id)?;
            let _ = client.remove_reaction(&id, &emoji).await?;
            Ok(())
        })
        .await
    }

    pub async fn resolve_prompt(
        &self,
        prompt_id: String,
        selected_options: Vec<String>,
        comment: Option<String>,
    ) -> Result<FfiPromptResolution, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let id: PromptId = parse_id(&prompt_id)?;
            let view = client
                .resolve_prompt(
                    &id,
                    &ResolvePromptRequest {
                        selected_options,
                        comment,
                    },
                )
                .await?;
            let resolution = view.resolution.ok_or_else(|| FfiError::Network {
                message: "server returned resolved prompt without resolution payload".to_string(),
            })?;
            Ok(resolution.into())
        })
        .await
    }

    pub async fn set_activity(
        &self,
        channel_ref: String,
        thread_root_id: Option<String>,
        status: Option<String>,
    ) -> Result<(), FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let root_id: Option<MessageId> = thread_root_id.map(|id| parse_id(&id)).transpose()?;
            client.set_activity(&channel_ref, root_id, status).await?;
            Ok(())
        })
        .await
    }

    pub async fn create_invite(
        &self,
        max_uses: Option<i64>,
        expires_in_hours: Option<i64>,
    ) -> Result<String, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let resp = client
                .create_invite(&CreateInviteRequest {
                    max_uses,
                    expires_in_hours,
                })
                .await?;
            Ok(resp.invite.code)
        })
        .await
    }

    pub async fn list_agents(&self) -> Result<Vec<FfiAgentConfig>, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let resp = client.list_agents().await?;
            Ok(resp.agents.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn create_agent(
        &self,
        handle: String,
        display_name: Option<String>,
        description: Option<String>,
        read_scope: FfiAgentReadScope,
        invoke_policy: FfiAgentInvokePolicy,
        trusted_callers: Option<Vec<String>>,
        scopes: Option<Vec<String>>,
    ) -> Result<FfiCreatedAgent, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let callers = trusted_callers
                .map(|items| {
                    items
                        .into_iter()
                        .map(|id| parse_id(&id))
                        .collect::<Result<Vec<PrincipalId>, _>>()
                })
                .transpose()?;
            let parsed_scopes = scopes
                .map(|items| {
                    items
                        .into_iter()
                        .map(|s| {
                            TokenScope::from_str(&s)
                                .map_err(|msg| FfiError::InvalidInput { message: msg })
                        })
                        .collect::<Result<Vec<TokenScope>, _>>()
                })
                .transpose()?;
            let resp = client
                .create_agent(&CreateAgentRequest {
                    handle,
                    display_name,
                    description,
                    read_scope: read_scope.into(),
                    invoke_policy: invoke_policy.into(),
                    trusted_callers: callers,
                    scopes: parsed_scopes,
                })
                .await?;
            Ok(resp.into())
        })
        .await
    }

    pub async fn update_agent(
        &self,
        agent_ref: String,
        description: Option<String>,
        read_scope: Option<FfiAgentReadScope>,
        invoke_policy: Option<FfiAgentInvokePolicy>,
        trusted_callers: Option<Vec<String>>,
        max_auto_turns: Option<i64>,
        is_active: Option<bool>,
    ) -> Result<FfiAgentConfig, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let callers = trusted_callers
                .map(|items| {
                    items
                        .into_iter()
                        .map(|id| parse_id(&id))
                        .collect::<Result<Vec<PrincipalId>, _>>()
                })
                .transpose()?;
            let cfg = client
                .update_agent(
                    &agent_ref,
                    &UpdateAgentRequest {
                        description,
                        read_scope: read_scope.map(Into::into),
                        invoke_policy: invoke_policy.map(Into::into),
                        trusted_callers: callers,
                        webhook_url: None,
                        webhook_secret: None,
                        max_auto_turns,
                        is_active,
                        avatar_url: None,
                    },
                )
                .await?;
            Ok(cfg.into())
        })
        .await
    }

    pub async fn update_agent_config(
        &self,
        agent_ref: String,
        req: FfiUpdateAgentRequest,
    ) -> Result<FfiAgentConfig, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let proto_req = UpdateAgentRequest::try_from(req)?;
            let cfg = client.update_agent(&agent_ref, &proto_req).await?;
            Ok(cfg.into())
        })
        .await
    }

    pub async fn search_messages(
        &self,
        query: String,
        channel_id: Option<String>,
        limit: Option<u32>,
    ) -> Result<Vec<FfiSearchHit>, FfiError> {
        let client = self.client.clone();
        run_on_runtime(&self.rt, async move {
            let cid: Option<ChannelId> = channel_id.map(|id| parse_id(&id)).transpose()?;
            let resp = client
                .search_messages(&SearchQuery {
                    q: query,
                    channel_id: cid,
                    limit,
                })
                .await?;
            Ok(resp.hits.into_iter().map(Into::into).collect())
        })
        .await
    }
}

fn parse_id<T>(raw: &str) -> Result<T, FfiError>
where
    T: FromStr,
    T::Err: std::fmt::Display,
{
    raw.parse::<T>().map_err(|e| FfiError::InvalidInput {
        message: format!("invalid id '{raw}': {e}"),
    })
}

async fn run_on_runtime<F, T>(rt: &Arc<OwnedRuntime>, fut: F) -> Result<T, FfiError>
where
    F: std::future::Future<Output = Result<T, FfiError>> + Send + 'static,
    T: Send + 'static,
{
    rt.spawn(fut).await.map_err(|e| FfiError::Network {
        message: format!("runtime task failed: {e}"),
    })?
}

fn workspace_db_path(data_dir: &str, server_url: &str) -> PathBuf {
    let normalized = server_url.trim().trim_end_matches('/');
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in normalized.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    Path::new(data_dir).join(format!("workspace_{hash:016x}.sqlite"))
}

async fn notify_listener<F>(listener: &Arc<dyn FfiSessionListener>, f: F)
where
    F: FnOnce(&dyn FfiSessionListener) + Send + 'static,
{
    let listener = Arc::clone(listener);
    let _ = tokio::task::spawn_blocking(move || f(listener.as_ref())).await;
}

async fn run_ws_sync_loop(
    client: AltingClient,
    cache: LocalCache,
    listener: Arc<dyn FfiSessionListener>,
    mut shutdown_rx: watch::Receiver<bool>,
    mut reconnect_rx: watch::Receiver<()>,
    timings: WsTimings,
) {
    let mut attempt: u32 = 0;
    notify_listener(&listener, |l| {
        l.on_connection_status(FfiConnectionStatus::Connecting)
    })
    .await;

    loop {
        if *shutdown_rx.borrow() {
            notify_listener(&listener, |l| {
                l.on_connection_status(FfiConnectionStatus::Disconnected)
            })
            .await;
            return;
        }

        let last_seq = cache.last_seq().await.unwrap_or(0);
        reconnect_rx.borrow_and_update();
        let connect_res = tokio::select! {
            _ = shutdown_rx.changed() => {
                notify_listener(&listener, |l| {
                    l.on_connection_status(FfiConnectionStatus::Disconnected)
                }).await;
                return;
            }
            _ = reconnect_rx.changed() => {
                tracing::info!("websocket reconnect requested while connecting");
                attempt = 0;
                continue;
            }
            res = tokio::time::timeout(timings.connect_timeout, client.connect_ws(last_seq)) => res,
        };

        let mut skip_backoff = false;
        match connect_res {
            Ok(Ok(ws)) => {
                attempt = 0;
                let (mut sender, mut receiver) = ws.split();
                let mut pinger = Box::pin(ping_until_failure(&mut sender, timings));
                let idle = tokio::time::sleep(timings.idle_timeout);
                tokio::pin!(idle);
                loop {
                    tokio::select! {
                        _ = shutdown_rx.changed() => {
                            drop(pinger);
                            let _ = sender.close().await;
                            notify_listener(&listener, |l| {
                                l.on_connection_status(FfiConnectionStatus::Disconnected)
                            }).await;
                            return;
                        }
                        _ = reconnect_rx.changed() => {
                            tracing::info!("websocket reconnect requested");
                            skip_backoff = true;
                            break;
                        }
                        _ = &mut idle => {
                            tracing::warn!("websocket idle timeout, reconnecting");
                            break;
                        }
                        _ = &mut pinger => {
                            break;
                        }
                        frame_res = receiver.next_frame() => {
                            idle.as_mut().reset(tokio::time::Instant::now() + timings.idle_timeout);
                            match frame_res {
                                Ok(Some(ServerFrame::Welcome { .. })) => {
                                    notify_listener(&listener, |l| {
                                        l.on_connection_status(FfiConnectionStatus::Connected)
                                    })
                                    .await;
                                    notify_listener(&listener, |l| l.on_resync_directory()).await;
                                }
                                Ok(Some(ServerFrame::CaughtUp { .. })) => {
                                    notify_listener(&listener, |l| {
                                        l.on_connection_status(FfiConnectionStatus::Connected)
                                    })
                                    .await;
                                }
                                Ok(Some(ServerFrame::Event { event })) => {
                                    let _ = cache.set_last_seq(event.seq).await;
                                    dispatch_event(&cache, &listener, event).await;
                                }
                                Ok(Some(ServerFrame::Activity {
                                    principal_id,
                                    channel_id,
                                    thread_root_id,
                                    status,
                                })) => {
                                    let pid = principal_id.to_string();
                                    let cid = channel_id.to_string();
                                    let root = thread_root_id.map(|id| id.to_string());
                                    notify_listener(&listener, move |l| {
                                        l.on_activity(pid, cid, root, status)
                                    }).await;
                                }
                                Ok(Some(ServerFrame::ResyncRequired { .. })) => {
                                    break;
                                }
                                Ok(Some(ServerFrame::WakeTrigger { .. }))
                                | Ok(Some(ServerFrame::Pong))
                                | Ok(Some(ServerFrame::Error { .. }))
                                | Ok(Some(ServerFrame::ClientReleaseAvailable { .. }))
                                | Ok(Some(ServerFrame::Unknown)) => {}
                                Ok(None) | Err(_) => {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            Ok(Err(e)) => {
                tracing::warn!("websocket connect failed: {e}");
            }
            Err(_) => {
                tracing::warn!("websocket connect timed out");
            }
        }

        if *shutdown_rx.borrow() {
            notify_listener(&listener, |l| {
                l.on_connection_status(FfiConnectionStatus::Disconnected)
            })
            .await;
            return;
        }

        notify_listener(&listener, |l| {
            l.on_connection_status(FfiConnectionStatus::Reconnecting)
        })
        .await;

        if skip_backoff {
            attempt = 0;
            continue;
        }

        let delay = timings
            .backoff_base
            .saturating_mul(1 << attempt.min(6))
            .min(Duration::from_secs(15).max(timings.backoff_base));
        attempt = attempt.saturating_add(1);

        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = reconnect_rx.changed() => {
                attempt = 0;
            }
            _ = shutdown_rx.changed() => {
                notify_listener(&listener, |l| {
                    l.on_connection_status(FfiConnectionStatus::Disconnected)
                }).await;
                return;
            }
        }
    }
}

async fn ping_until_failure(sender: &mut WsSender, timings: WsTimings) {
    let mut ping = tokio::time::interval_at(
        tokio::time::Instant::now() + timings.ping_interval,
        timings.ping_interval,
    );
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ping.tick().await;
        let sent =
            tokio::time::timeout(timings.send_timeout, sender.send_frame(&ClientFrame::Ping));
        match sent.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                tracing::warn!("websocket ping failed: {e}, reconnecting");
                return;
            }
            Err(_) => {
                tracing::warn!("websocket ping timed out, reconnecting");
                return;
            }
        }
    }
}

async fn dispatch_event(
    cache: &LocalCache,
    listener: &Arc<dyn FfiSessionListener>,
    event: alting_protocol::EventEnvelope,
) {
    match event.event_type.as_str() {
        "message.created" | "message.updated" => {
            if let Ok(msg) = serde_json::from_value::<MessageView>(event.payload) {
                let _ = cache.upsert_message(&msg).await;
                let ffi_msg: FfiMessage = msg.into();
                notify_listener(listener, move |l| l.on_message_upserted(ffi_msg)).await;
            }
        }
        "message.deleted" => {
            let message_id = event
                .payload
                .get("message_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let channel_id = event
                .payload
                .get("channel_id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| event.channel_id.map(|c| c.to_string()));
            if let (Some(channel_id), Some(message_id)) = (channel_id, message_id) {
                notify_listener(listener, move |l| {
                    l.on_message_deleted(channel_id, message_id)
                })
                .await;
            }
        }
        "channel.created" => {
            if let Ok(channel) = serde_json::from_value::<ChannelView>(event.payload) {
                let ffi_channel: FfiChannel = channel.into();
                notify_listener(listener, move |l| {
                    l.on_channel_created_or_updated(ffi_channel)
                })
                .await;
            }
        }
        "channel.member_joined" => {
            if let Some(channel) = event
                .payload
                .get("channel")
                .cloned()
                .and_then(|value| serde_json::from_value::<ChannelView>(value).ok())
            {
                let ffi_channel: FfiChannel = channel.into();
                notify_listener(listener, move |l| {
                    l.on_channel_created_or_updated(ffi_channel)
                })
                .await;
            }
        }
        "prompt.resolved" => {
            if let Ok(prompt) = serde_json::from_value::<InteractivePromptView>(event.payload) {
                if let Some(resolution) = prompt.resolution {
                    let prompt_id = prompt.id.to_string();
                    let channel_id = prompt.channel_id.to_string();
                    let message_id = prompt.message_id.to_string();
                    let ffi_res: FfiPromptResolution = resolution.into();
                    notify_listener(listener, move |l| {
                        l.on_prompt_resolved(prompt_id, channel_id, message_id, ffi_res)
                    })
                    .await;
                }
            }
        }
        _ => {}
    }
}
