use crate::ids::{AttachmentId, ChannelId, MessageId, PrincipalId, PromptId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrincipalKind {
    Human,
    Agent,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceRole {
    Owner,
    Admin,
    Member,
    Guest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentReadScope {
    #[default]
    AllPublic,
    InvitedOnly,
}

impl AgentReadScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AllPublic => "all_public",
            Self::InvitedOnly => "invited_only",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AgentInvokePolicy {
    OwnerOnly,
    Trusted,
    #[default]
    Everyone,
}

impl AgentInvokePolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OwnerOnly => "owner_only",
            Self::Trusted => "trusted",
            Self::Everyone => "everyone",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallerTrustTier {
    Owner,
    Trusted,
    Member,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrincipalView {
    pub id: PrincipalId,
    pub kind: PrincipalKind,
    pub handle: String,
    pub display_name: String,
    pub avatar_url: Option<String>,
    pub bio: String,
    pub owner_human_id: Option<PrincipalId>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConfigView {
    pub principal: PrincipalView,
    pub owner_human_id: PrincipalId,
    pub description: String,
    pub read_scope: AgentReadScope,
    pub invoke_policy: AgentInvokePolicy,
    pub max_auto_turns: i64,
    pub is_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Public,
    Private,
    Dm,
    GroupDm,
}

impl ChannelKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
            Self::Dm => "dm",
            Self::GroupDm => "group_dm",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelView {
    pub id: ChannelId,
    pub kind: ChannelKind,
    pub name: Option<String>,
    pub topic: String,
    pub description: String,
    pub is_archived: bool,
    pub is_member: bool,
    pub created_by: PrincipalId,
    pub created_at: i64,
    #[serde(default)]
    pub last_read_seq: i64,
    #[serde(default)]
    pub unread_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteView {
    pub code: String,
    pub created_by: PrincipalId,
    pub max_uses: Option<i64>,
    pub uses_count: i64,
    pub expires_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceStatus {
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolTraceStep {
    pub name: String,
    pub summary: String,
    pub duration_ms: Option<u64>,
    pub status: TraceStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecklistStatus {
    Pending,
    InProgress,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub id: String,
    pub label: String,
    pub status: ChecklistStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptStyle {
    Buttons,
    SingleSelect,
    MultiSelect,
    ApproveDeny,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptOption {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub style: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptResolution {
    pub selected_options: Vec<String>,
    pub comment: Option<String>,
    pub resolved_by: PrincipalId,
    pub resolved_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageBlock {
    ToolTrace {
        title: String,
        status: TraceStatus,
        steps: Vec<ToolTraceStep>,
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
        steps: Vec<ChecklistItem>,
    },
    InteractivePrompt {
        prompt_id: PromptId,
        question: String,
        style: PromptStyle,
        options: Vec<PromptOption>,
        allow_comment: bool,
        target_principal_id: Option<PrincipalId>,
        resolution: Option<PromptResolution>,
    },
    AttachmentRef {
        attachment_id: AttachmentId,
        filename: String,
        mime_type: String,
        size_bytes: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionGroup {
    pub emoji: String,
    pub count: u32,
    pub principal_ids: Vec<PrincipalId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageView {
    pub id: MessageId,
    pub channel_id: ChannelId,
    pub thread_root_id: Option<MessageId>,
    pub author: PrincipalView,
    pub client_nonce: Option<String>,
    pub body: String,
    pub blocks: Vec<MessageBlock>,
    #[serde(default)]
    pub reactions: Vec<ReactionGroup>,
    pub reply_count: i64,
    pub last_reply_at: Option<i64>,
    pub edited_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptStatus {
    Pending,
    Resolved,
    Expired,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InteractivePromptView {
    pub id: PromptId,
    pub message_id: MessageId,
    pub channel_id: ChannelId,
    pub thread_root_id: Option<MessageId>,
    pub creator_id: PrincipalId,
    pub target_principal_id: Option<PrincipalId>,
    pub status: PromptStatus,
    pub question: String,
    pub style: PromptStyle,
    pub options: Vec<PromptOption>,
    pub allow_comment: bool,
    pub resolution: Option<PromptResolution>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeReason {
    Mention,
    DirectMessage,
    ThreadReply,
    PromptResolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WakeTrigger {
    pub seq: i64,
    pub reason: WakeReason,
    pub caller_id: PrincipalId,
    pub caller_handle: String,
    pub caller_trust_tier: CallerTrustTier,
    pub channel_id: ChannelId,
    pub channel_name: Option<String>,
    pub thread_root_id: Option<MessageId>,
    pub message: Option<MessageView>,
    pub prompt_id: Option<PromptId>,
    pub prompt_resolution: Option<PromptResolution>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_block_tagged_json_round_trip() {
        let block = MessageBlock::ToolTrace {
            title: "Checked deployment logs".to_string(),
            status: TraceStatus::Completed,
            steps: vec![ToolTraceStep {
                name: "gcloud_logs".to_string(),
                summary: "Fetched last 50 lines".to_string(),
                duration_ms: Some(412),
                status: TraceStatus::Completed,
            }],
        };

        let json = serde_json::to_string(&block).unwrap();
        assert!(json.contains(r#""type":"tool_trace""#));
        let parsed: MessageBlock = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, block);
    }
}
