use alting_protocol::{
    AgentConfigView, AgentInvokePolicy, AgentReadScope, ChannelId, ChannelKind, ChannelView,
    CreateAgentRequest, EventEnvelope, InteractivePromptView, MessageBlock, MessageId, MessageView,
    PrincipalId, PrincipalKind, PrincipalView, PromptId, PromptOption, PromptStyle, SearchHit,
    UpdateAgentRequest,
};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const QUICK_EMOJIS: [&str; 4] = ["👀", "✅", "👍", "🚀"];
pub const SECRET_COPY_NOTE: &str = "Copy this now, it won't be shown again.";
pub const COMPACT_COLLAPSE_COLS: u16 = 76;
pub const COMPACT_EXPAND_COLS: u16 = 82;
pub const INSPECTOR_OVERLAY_COLS: u16 = 104;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    Sidebar,
    Timeline,
    Composer,
    Inspector,
    InspectorComposer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorKind {
    Thread,
    Pins,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected,
    Reconnecting,
    Disconnected,
}

impl ConnectionState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Connected => "live",
            Self::Reconnecting => "reconnecting",
            Self::Disconnected => "offline",
        }
    }
}

#[derive(Debug, Clone)]
pub enum SidebarEntry {
    Channel(ChannelView),
    Direct {
        channel: Option<ChannelView>,
        principal: Option<PrincipalView>,
        agent: Option<AgentConfigView>,
        label: String,
    },
}

impl SidebarEntry {
    pub fn channel_id(&self) -> Option<&ChannelId> {
        match self {
            Self::Channel(ch) => Some(&ch.id),
            Self::Direct { channel, .. } => channel.as_ref().map(|c| &c.id),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Channel(ch) => channel_display_name(ch),
            Self::Direct { label, .. } => label.clone(),
        }
    }

    pub fn is_channel(&self) -> bool {
        matches!(self, Self::Channel(_))
    }
}

#[derive(Debug, Clone, Default)]
pub struct DirectorySnapshot {
    pub channels: Option<Vec<ChannelView>>,
    pub agents: Option<Vec<AgentConfigView>>,
    pub principals: Option<Vec<PrincipalView>>,
}

#[derive(Debug, Clone, Default)]
pub struct ComposerState {
    pub text: String,
    /// Cursor position in Unicode scalar values (`char` index).
    pub cursor: usize,
    pub mention_index: usize,
    pub dismissed_mention: Option<String>,
}

impl ComposerState {
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.cursor = self.text.chars().count();
        self.mention_index = 0;
        self.dismissed_mention = None;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.mention_index = 0;
        self.dismissed_mention = None;
    }

    pub fn byte_index(&self) -> usize {
        char_to_byte_idx(&self.text, self.cursor)
    }

    pub fn insert_char(&mut self, c: char) {
        let idx = self.byte_index();
        self.text.insert(idx, c);
        self.cursor += 1;
        self.mention_index = 0;
        self.dismissed_mention = None;
    }

    pub fn insert_str(&mut self, s: &str) {
        let idx = self.byte_index();
        self.text.insert_str(idx, s);
        self.cursor += s.chars().count();
        self.mention_index = 0;
        self.dismissed_mention = None;
    }

    pub fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let end = self.byte_index();
        self.cursor -= 1;
        let start = self.byte_index();
        self.text.replace_range(start..end, "");
        self.mention_index = 0;
        self.dismissed_mention = None;
    }

    pub fn delete_forward(&mut self) {
        let total = self.text.chars().count();
        if self.cursor >= total {
            return;
        }
        let start = self.byte_index();
        let end = char_to_byte_idx(&self.text, self.cursor + 1);
        self.text.replace_range(start..end, "");
        self.mention_index = 0;
    }

    pub fn move_left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn move_right(&mut self) {
        let total = self.text.chars().count();
        if self.cursor < total {
            self.cursor += 1;
        }
    }

    pub fn move_home(&mut self) {
        self.cursor = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor = self.text.chars().count();
    }

    pub fn kill_to_start(&mut self) {
        let idx = self.byte_index();
        self.text.replace_range(0..idx, "");
        self.cursor = 0;
    }

    pub fn is_cursor_on_top_line(&self) -> bool {
        let prefix = &self.text[..self.byte_index()];
        !prefix.contains('\n')
    }

    /// Detects an active `@query` mention token ending at the cursor.
    pub fn active_mention(&self) -> Option<(usize, usize, String)> {
        let byte_end = self.byte_index();
        let before = &self.text[..byte_end];
        let at_pos = before.rfind('@')?;
        if at_pos > 0 {
            let prev = before[..at_pos].chars().next_back()?;
            if prev.is_alphanumeric() || prev == '_' || prev == '-' {
                return None;
            }
        }
        let query = &before[at_pos + 1..];
        if query
            .chars()
            .any(|c| c.is_whitespace() || !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
        {
            return None;
        }
        let token = before[at_pos..].to_string();
        if self.dismissed_mention.as_deref() == Some(token.as_str()) {
            return None;
        }
        Some((at_pos, byte_end, query.to_string()))
    }

    pub fn apply_mention(&mut self, handle: &str) -> bool {
        let Some((start, end, _)) = self.active_mention() else {
            return false;
        };
        let replacement = format!("@{handle} ");
        self.text.replace_range(start..end, &replacement);
        let new_byte_pos = start + replacement.len();
        self.cursor = self.text[..new_byte_pos].chars().count();
        self.mention_index = 0;
        self.dismissed_mention = None;
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    SignIn,
    CreateOwner,
    Register,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginField {
    Url,
    InviteCode,
    Username,
    DisplayName,
    Password,
    ConfirmPassword,
}

#[derive(Debug, Clone)]
pub struct LoginModal {
    pub mode: AuthMode,
    pub url: String,
    pub invite_code: String,
    pub username: String,
    pub display_name: String,
    pub password: String,
    pub confirm_password: String,
    pub server_bootstrapped: Option<bool>,
    pub active_field: LoginField,
    pub submitting: bool,
    pub error: Option<String>,
}

impl LoginModal {
    pub fn new(default_url: String, default_user: Option<String>) -> Self {
        let active_field = if default_url.trim().is_empty() {
            LoginField::Url
        } else if default_user.as_deref().unwrap_or("").is_empty() {
            LoginField::Username
        } else {
            LoginField::Password
        };
        Self {
            mode: AuthMode::SignIn,
            url: default_url,
            invite_code: String::new(),
            username: default_user.unwrap_or_default(),
            display_name: String::new(),
            password: String::new(),
            confirm_password: String::new(),
            server_bootstrapped: None,
            active_field,
            submitting: false,
            error: None,
        }
    }

    pub fn for_invite(server_url: String, invite_code: String) -> Self {
        let active_field = if server_url.trim().is_empty() {
            LoginField::Url
        } else if invite_code.trim().is_empty() {
            LoginField::InviteCode
        } else {
            LoginField::Username
        };
        Self {
            mode: AuthMode::Register,
            url: server_url,
            invite_code,
            username: String::new(),
            display_name: String::new(),
            password: String::new(),
            confirm_password: String::new(),
            server_bootstrapped: None,
            active_field,
            submitting: false,
            error: None,
        }
    }

    pub fn set_mode(&mut self, mode: AuthMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.error = None;
        if mode == AuthMode::Register && self.invite_code.trim().is_empty() {
            self.active_field = LoginField::InviteCode;
            return;
        }
        if !self.fields().contains(&self.active_field) {
            self.active_field = LoginField::Username;
        }
    }

    pub fn cycle_mode(&mut self, forward: bool) {
        let order = [AuthMode::SignIn, AuthMode::CreateOwner, AuthMode::Register];
        let idx = order
            .iter()
            .position(|mode| *mode == self.mode)
            .unwrap_or(0);
        let next = if forward {
            order[(idx + 1) % order.len()]
        } else {
            order[(idx + order.len() - 1) % order.len()]
        };
        self.set_mode(next);
    }

    pub fn toggle_mode(&mut self) {
        self.cycle_mode(true);
    }

    pub fn submit_block(&self) -> Option<&'static str> {
        match self.mode {
            AuthMode::SignIn => {
                if self.url.trim().is_empty()
                    || self.username.trim().is_empty()
                    || self.password.is_empty()
                {
                    Some("Enter server URL, username, and password.")
                } else {
                    None
                }
            }
            AuthMode::Register => {
                if self.url.trim().is_empty()
                    || self.invite_code.trim().is_empty()
                    || self.username.trim().is_empty()
                    || self.password.is_empty()
                {
                    Some("Enter server URL, invite code, username, and password.")
                } else {
                    None
                }
            }
            AuthMode::CreateOwner => {
                if self.url.trim().is_empty()
                    || self.username.trim().is_empty()
                    || self.password.is_empty()
                {
                    Some("Enter server URL, username, and password.")
                } else if self.password != self.confirm_password {
                    Some("Passwords do not match.")
                } else {
                    None
                }
            }
        }
    }

    pub fn sign_in_failure_message(&self, api_error: &str) -> String {
        if self.mode == AuthMode::SignIn && self.server_bootstrapped == Some(false) {
            "This server has no owner yet.".to_string()
        } else {
            api_error.to_string()
        }
    }

    /// If an invite link (e.g. `https://host/join/CODE`) was pasted into the server field,
    /// automatically split it into `url` + `invite_code` and switch to `AuthMode::Register`.
    pub fn apply_invite_link_if_present(&mut self) -> bool {
        if let Some(parsed) = crate::invite_link::parse_invite_link(&self.url) {
            self.url = parsed.server_url;
            self.invite_code = parsed.invite_code;
            self.mode = AuthMode::Register;
            self.error = None;
            if self.username.trim().is_empty() {
                self.active_field = LoginField::Username;
            } else {
                self.active_field = LoginField::Password;
            }
            return true;
        }
        false
    }

    pub fn fields(&self) -> &'static [LoginField] {
        match self.mode {
            AuthMode::SignIn => &[LoginField::Url, LoginField::Username, LoginField::Password],
            AuthMode::CreateOwner => &[
                LoginField::Url,
                LoginField::Username,
                LoginField::DisplayName,
                LoginField::Password,
                LoginField::ConfirmPassword,
            ],
            AuthMode::Register => &[
                LoginField::Url,
                LoginField::InviteCode,
                LoginField::Username,
                LoginField::DisplayName,
                LoginField::Password,
            ],
        }
    }

    pub fn next_field(&mut self) {
        let fields = self.fields();
        let idx = fields
            .iter()
            .position(|f| *f == self.active_field)
            .unwrap_or(0);
        self.active_field = fields[(idx + 1) % fields.len()];
    }

    pub fn prev_field(&mut self) {
        let fields = self.fields();
        let idx = fields
            .iter()
            .position(|f| *f == self.active_field)
            .unwrap_or(0);
        self.active_field = fields[(idx + fields.len() - 1) % fields.len()];
    }

    pub fn active_value_mut(&mut self) -> &mut String {
        match self.active_field {
            LoginField::Url => &mut self.url,
            LoginField::InviteCode => &mut self.invite_code,
            LoginField::Username => &mut self.username,
            LoginField::DisplayName => &mut self.display_name,
            LoginField::Password => &mut self.password,
            LoginField::ConfirmPassword => &mut self.confirm_password,
        }
    }
}

#[derive(Debug, Clone)]
pub enum QuickItem {
    Channel(ChannelView),
    Direct {
        label: String,
        channel_id: Option<ChannelId>,
        principal_id: Option<PrincipalId>,
    },
    SearchHit(SearchHit),
}

#[derive(Debug, Clone, Default)]
pub struct QuickSwitcherModal {
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub selected: usize,
    pub searching: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateChannelField {
    Name,
    Topic,
    Private,
}

#[derive(Debug, Clone)]
pub struct CreateChannelModal {
    pub name: String,
    pub topic: String,
    pub is_private: bool,
    pub active_field: CreateChannelField,
    pub submitting: bool,
    pub error: Option<String>,
}

impl Default for CreateChannelModal {
    fn default() -> Self {
        Self {
            name: String::new(),
            topic: String::new(),
            is_private: false,
            active_field: CreateChannelField::Name,
            submitting: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddBotMode {
    Create,
    AddExisting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddBotField {
    Handle,
    DisplayName,
    InvokePolicy,
    WebhookUrl,
    WebhookSecret,
}

const ADD_BOT_FIELDS: [AddBotField; 5] = [
    AddBotField::Handle,
    AddBotField::DisplayName,
    AddBotField::InvokePolicy,
    AddBotField::WebhookUrl,
    AddBotField::WebhookSecret,
];

impl AddBotField {
    pub fn next(self) -> Self {
        let idx = ADD_BOT_FIELDS
            .iter()
            .position(|field| *field == self)
            .unwrap_or(0);
        ADD_BOT_FIELDS[(idx + 1) % ADD_BOT_FIELDS.len()]
    }

    pub fn prev(self) -> Self {
        let idx = ADD_BOT_FIELDS
            .iter()
            .position(|field| *field == self)
            .unwrap_or(0);
        ADD_BOT_FIELDS[(idx + ADD_BOT_FIELDS.len() - 1) % ADD_BOT_FIELDS.len()]
    }
}

pub fn cycle_invoke_policy(policy: AgentInvokePolicy) -> AgentInvokePolicy {
    match policy {
        AgentInvokePolicy::OwnerOnly => AgentInvokePolicy::Trusted,
        AgentInvokePolicy::Trusted => AgentInvokePolicy::Everyone,
        AgentInvokePolicy::Everyone => AgentInvokePolicy::OwnerOnly,
    }
}

#[derive(Debug, Clone)]
pub struct AddBotForm {
    pub mode: AddBotMode,
    pub handle: String,
    pub display_name: String,
    pub invoke_policy: AgentInvokePolicy,
    pub webhook_url: String,
    pub webhook_secret: String,
    pub active_field: AddBotField,
    pub existing_index: usize,
    pub submitting: bool,
    pub error: Option<String>,
}

impl Default for AddBotForm {
    fn default() -> Self {
        Self {
            mode: AddBotMode::Create,
            handle: String::new(),
            display_name: String::new(),
            invoke_policy: AgentInvokePolicy::Everyone,
            webhook_url: String::new(),
            webhook_secret: String::new(),
            active_field: AddBotField::Handle,
            existing_index: 0,
            submitting: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BotCreateSubmission {
    pub request: CreateAgentRequest,
    pub webhook_url: Option<String>,
    pub webhook_secret: Option<String>,
}

impl BotCreateSubmission {
    pub fn webhook_update(&self) -> Option<UpdateAgentRequest> {
        if self.webhook_url.is_none() && self.webhook_secret.is_none() {
            return None;
        }
        Some(UpdateAgentRequest {
            webhook_url: self.webhook_url.clone().map(Some),
            webhook_secret: self.webhook_secret.clone().map(Some),
            ..Default::default()
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddExistingBot {
    pub channel_ref: String,
    pub principal_id: PrincipalId,
}

impl AddBotForm {
    pub fn set_mode(&mut self, mode: AddBotMode) {
        self.mode = mode;
        self.error = None;
    }

    pub fn cycle_policy(&mut self) {
        self.invoke_policy = cycle_invoke_policy(self.invoke_policy);
    }

    pub fn move_existing(&mut self, delta: isize, len: usize) {
        if len == 0 {
            self.existing_index = 0;
            return;
        }
        let len = len as isize;
        let cur = self.existing_index as isize;
        self.existing_index = ((cur + delta).rem_euclid(len)) as usize;
    }

    pub fn text_field_mut(&mut self) -> Option<&mut String> {
        match self.active_field {
            AddBotField::Handle => Some(&mut self.handle),
            AddBotField::DisplayName => Some(&mut self.display_name),
            AddBotField::WebhookUrl => Some(&mut self.webhook_url),
            AddBotField::WebhookSecret => Some(&mut self.webhook_secret),
            AddBotField::InvokePolicy => None,
        }
    }

    pub fn create_submission(&self) -> Result<BotCreateSubmission, String> {
        let handle = self.handle.trim().trim_start_matches('@').to_string();
        if handle.is_empty() {
            return Err("Handle is required".to_string());
        }
        let display_name = {
            let trimmed = self.display_name.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        };
        Ok(BotCreateSubmission {
            request: CreateAgentRequest {
                handle,
                display_name,
                description: None,
                read_scope: AgentReadScope::AllPublic,
                invoke_policy: self.invoke_policy,
                trusted_callers: None,
                scopes: None,
            },
            webhook_url: nonempty_trim(&self.webhook_url),
            webhook_secret: nonempty_trim(&self.webhook_secret),
        })
    }

    pub fn add_existing(
        &self,
        channel: Option<&ChannelView>,
        agents: &[AgentConfigView],
    ) -> Result<AddExistingBot, String> {
        let channel = channel.ok_or_else(|| "Select a channel first".to_string())?;
        if agents.is_empty() {
            return Err("No bots yet. Create one first.".to_string());
        }
        let index = self.existing_index.min(agents.len() - 1);
        let agent = &agents[index];
        Ok(AddExistingBot {
            channel_ref: channel_ref(channel),
            principal_id: agent.principal.id.clone(),
        })
    }
}

#[derive(Debug, Clone)]
pub enum AddBotModal {
    Form(AddBotForm),
    Token {
        handle: String,
        token: String,
        webhook_error: Option<String>,
    },
}

impl AddBotModal {
    pub fn show_token(handle: String, token: String, webhook_error: Option<String>) -> Self {
        Self::Token {
            handle,
            token,
            webhook_error,
        }
    }

    pub fn apply_server_error(&mut self, message: String) {
        if let Self::Form(form) = self {
            form.submitting = false;
            form.error = Some(message);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteModal {
    Working,
    Link { url: String },
    Failed { message: String },
}

impl InviteModal {
    pub fn from_code(server_url: &str, code: &str) -> Self {
        Self::Link {
            url: crate::invite_link::format_invite_link(server_url, code),
        }
    }

    pub fn fail(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
        }
    }
}

fn nonempty_trim(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn channel_ref(channel: &ChannelView) -> String {
    channel
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| name.to_ascii_lowercase())
        .unwrap_or_else(|| channel.id.as_str().to_string())
}

#[derive(Debug, Clone)]
pub struct PromptResolveModal {
    pub prompt_id: PromptId,
    pub question: String,
    pub style: PromptStyle,
    pub options: Vec<PromptOption>,
    pub allow_comment: bool,
    pub cursor: usize,
    pub selected: HashSet<String>,
    pub comment: String,
    pub editing_comment: bool,
    pub submitting: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Modal {
    Login(LoginModal),
    QuickSwitcher(QuickSwitcherModal),
    CreateChannel(CreateChannelModal),
    AddBot(AddBotModal),
    Invite(InviteModal),
    PromptResolve(PromptResolveModal),
    Help,
    Update,
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub server_url: String,
    pub me: Option<PrincipalView>,
    pub connection: ConnectionState,

    pub channels: Vec<ChannelView>,
    pub agents: Vec<AgentConfigView>,
    pub principals: Vec<PrincipalView>,
    pub unread_counts: HashMap<ChannelId, usize>,
    unread_applied_through: i64,
    unread_synced: bool,
    unread_bumps: Vec<(ChannelId, i64)>,

    pub selected_channel_id: Option<ChannelId>,
    pub sidebar_index: usize,
    pub sidebar_visible: bool,
    pub user_prefers_sidebar: bool,
    pub is_compact: bool,
    pub terminal_width: u16,
    pub terminal_height: u16,

    pub focus: FocusPane,
    pub messages: Vec<MessageView>,
    pub pinned_ids: HashSet<MessageId>,
    pub pinned_messages: Vec<MessageView>,
    pub selected_message_idx: Option<usize>,
    pub scroll_from_bottom: usize,

    pub inspector: Option<InspectorKind>,
    pub active_thread_root: Option<MessageView>,
    pub thread_replies: Vec<MessageView>,
    pub thread_selected_idx: Option<usize>,
    pub thread_scroll_from_bottom: usize,
    pub pins_selected_idx: Option<usize>,

    pub composer: ComposerState,
    pub thread_composer: ComposerState,
    pub channel_drafts: HashMap<ChannelId, String>,
    pub thread_drafts: HashMap<MessageId, String>,

    pub editing_message_id: Option<MessageId>,
    pub pending_delete_id: Option<MessageId>,

    /// Keyed by channel_id (or principal_id) -> (status_text, updated_at)
    pub activities: HashMap<String, (String, Instant)>,
    pub status_toast: Option<(String, bool, Instant)>,
    pub modal: Option<Modal>,
    pub should_quit: bool,
    pub update: Option<crate::self_update::UpdateSession>,
    pub available_update: Option<String>,

    /// Layout rects recorded during render for mouse hit testing.
    pub sidebar_rect: ratatui::layout::Rect,
    pub timeline_rect: ratatui::layout::Rect,
    pub inspector_rect: ratatui::layout::Rect,
    pub composer_rect: ratatui::layout::Rect,
}

impl AppState {
    pub fn new(server_url: String) -> Self {
        Self {
            server_url,
            me: None,
            connection: ConnectionState::Connecting,
            channels: Vec::new(),
            agents: Vec::new(),
            principals: Vec::new(),
            unread_counts: HashMap::new(),
            unread_applied_through: 0,
            unread_synced: false,
            unread_bumps: Vec::new(),
            selected_channel_id: None,
            sidebar_index: 0,
            sidebar_visible: true,
            user_prefers_sidebar: true,
            is_compact: false,
            terminal_width: 120,
            terminal_height: 36,
            focus: FocusPane::Composer,
            messages: Vec::new(),
            pinned_ids: HashSet::new(),
            pinned_messages: Vec::new(),
            selected_message_idx: None,
            scroll_from_bottom: 0,
            inspector: None,
            active_thread_root: None,
            thread_replies: Vec::new(),
            thread_selected_idx: None,
            thread_scroll_from_bottom: 0,
            pins_selected_idx: None,
            composer: ComposerState::default(),
            thread_composer: ComposerState::default(),
            channel_drafts: HashMap::new(),
            thread_drafts: HashMap::new(),
            editing_message_id: None,
            pending_delete_id: None,
            activities: HashMap::new(),
            status_toast: None,
            modal: None,
            should_quit: false,
            update: None,
            available_update: None,
            sidebar_rect: ratatui::layout::Rect::default(),
            timeline_rect: ratatui::layout::Rect::default(),
            inspector_rect: ratatui::layout::Rect::default(),
            composer_rect: ratatui::layout::Rect::default(),
        }
    }

    pub fn update_terminal_size(&mut self, width: u16, height: u16) {
        self.terminal_width = width;
        self.terminal_height = height;
        if !self.is_compact && width < COMPACT_COLLAPSE_COLS {
            self.is_compact = true;
            self.sidebar_visible = false;
            if self.focus == FocusPane::Sidebar {
                self.focus = FocusPane::Timeline;
            }
        } else if self.is_compact && width >= COMPACT_EXPAND_COLS {
            self.is_compact = false;
            self.sidebar_visible = self.user_prefers_sidebar;
        }
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_visible = !self.sidebar_visible;
        if !self.is_compact {
            self.user_prefers_sidebar = self.sidebar_visible;
        }
        if !self.sidebar_visible && self.focus == FocusPane::Sidebar {
            self.focus = FocusPane::Timeline;
        } else if self.sidebar_visible && self.is_compact {
            self.focus = FocusPane::Sidebar;
        }
    }

    pub fn set_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.status_toast = Some((message.into(), is_error, Instant::now()));
    }

    pub fn expire_ephemeral(&mut self) {
        let now = Instant::now();
        self.activities
            .retain(|_, (_, ts)| now.duration_since(*ts) < Duration::from_secs(12));
        if let Some((_, _, ts)) = &self.status_toast {
            if now.duration_since(*ts) >= Duration::from_secs(4) {
                self.status_toast = None;
            }
        }
    }

    pub fn selected_channel(&self) -> Option<&ChannelView> {
        let id = self.selected_channel_id.as_ref()?;
        self.channels.iter().find(|c| &c.id == id)
    }

    pub fn sidebar_entries(&self) -> Vec<SidebarEntry> {
        let mut standard: Vec<ChannelView> = self
            .channels
            .iter()
            .filter(|c| !c.is_archived && matches!(c.kind, ChannelKind::Public | ChannelKind::Private))
            .cloned()
            .collect();
        standard.sort_by(|a, b| {
            let la = channel_display_name(a);
            let lb = channel_display_name(b);
            if la == "general" && lb != "general" {
                return std::cmp::Ordering::Less;
            }
            if lb == "general" && la != "general" {
                return std::cmp::Ordering::Greater;
            }
            channel_sort_rank(a.kind)
                .cmp(&channel_sort_rank(b.kind))
                .then_with(|| la.to_lowercase().cmp(&lb.to_lowercase()))
        });

        let mut direct: Vec<SidebarEntry> = Vec::new();
        let mut covered_principals: HashSet<PrincipalId> = HashSet::new();
        let me_id = self.me.as_ref().map(|m| &m.id);

        for ch in self
            .channels
            .iter()
            .filter(|c| !c.is_archived && matches!(c.kind, ChannelKind::Dm | ChannelKind::GroupDm))
        {
            let peer = self.resolve_dm_peer(ch);
            let agent = peer
                .as_ref()
                .and_then(|p| self.agents.iter().find(|a| a.principal.id == p.id))
                .cloned();
            if let Some(ref p) = peer {
                covered_principals.insert(p.id.clone());
            }
            if let Some(ref a) = agent {
                covered_principals.insert(a.principal.id.clone());
            }
            let label = peer
                .as_ref()
                .map(|p| format!("@{}", p.handle))
                .unwrap_or_else(|| channel_display_name(ch));
            direct.push(SidebarEntry::Direct {
                channel: Some(ch.clone()),
                principal: peer,
                agent,
                label,
            });
        }

        for agent in &self.agents {
            if !covered_principals.contains(&agent.principal.id) {
                covered_principals.insert(agent.principal.id.clone());
                direct.push(SidebarEntry::Direct {
                    channel: None,
                    principal: Some(agent.principal.clone()),
                    agent: Some(agent.clone()),
                    label: format!("@{}", agent.principal.handle),
                });
            }
        }

        for person in &self.principals {
            if person.kind == PrincipalKind::Human
                && me_id != Some(&person.id)
                && !covered_principals.contains(&person.id)
            {
                covered_principals.insert(person.id.clone());
                direct.push(SidebarEntry::Direct {
                    channel: None,
                    principal: Some(person.clone()),
                    agent: None,
                    label: format!("@{}", person.handle),
                });
            }
        }

        direct.sort_by(|a, b| a.label().to_lowercase().cmp(&b.label().to_lowercase()));

        let mut all: Vec<SidebarEntry> = standard.into_iter().map(SidebarEntry::Channel).collect();
        all.extend(direct);
        all
    }

    pub fn sync_sidebar_index_to_channel(&mut self) {
        let Some(selected) = self.selected_channel_id.as_ref() else {
            return;
        };
        let entries = self.sidebar_entries();
        if let Some(idx) = entries
            .iter()
            .position(|e| e.channel_id() == Some(selected))
        {
            self.sidebar_index = idx;
        }
    }

    pub fn owner_handle_for_principal(&self, principal: &PrincipalView) -> Option<String> {
        let owner_id = principal.owner_human_id.as_ref().or_else(|| {
            self.agents
                .iter()
                .find(|a| a.principal.id == principal.id)
                .map(|a| &a.owner_human_id)
        })?;
        self.principals
            .iter()
            .find(|p| &p.id == owner_id)
            .map(|p| p.handle.clone())
    }

    pub fn resolve_dm_peer(&self, channel: &ChannelView) -> Option<PrincipalView> {
        if channel.kind != ChannelKind::Dm {
            return None;
        }
        let named = channel.name.as_deref().and_then(|raw| {
            let clean = raw.strip_prefix('@').unwrap_or(raw);
            self.principal_by_handle(clean)
        });
        let me_id = self.me.as_ref().map(|me| &me.id);
        if let Some(peer) = named.clone() {
            if me_id != Some(&peer.id) {
                return Some(peer);
            }
        }
        if me_id != Some(&channel.created_by) {
            if let Some(creator) = self.principal_by_id(&channel.created_by) {
                return Some(creator);
            }
        }
        named
    }

    fn principal_by_handle(&self, handle: &str) -> Option<PrincipalView> {
        self.principals
            .iter()
            .find(|p| p.handle.eq_ignore_ascii_case(handle))
            .cloned()
            .or_else(|| {
                self.agents
                    .iter()
                    .find(|a| a.principal.handle.eq_ignore_ascii_case(handle))
                    .map(|a| a.principal.clone())
            })
    }

    fn principal_by_id(&self, id: &PrincipalId) -> Option<PrincipalView> {
        self.principals
            .iter()
            .find(|p| &p.id == id)
            .cloned()
            .or_else(|| {
                self.agents
                    .iter()
                    .find(|a| &a.principal.id == id)
                    .map(|a| a.principal.clone())
            })
    }

    pub fn mention_candidates(&self, query: &str) -> Vec<PrincipalView> {
        let needle = query.trim().to_lowercase();
        let mut seen = HashSet::new();
        let mut all = Vec::new();
        for a in &self.agents {
            if seen.insert(a.principal.id.clone()) {
                all.push(a.principal.clone());
            }
        }
        for p in &self.principals {
            if p.kind != PrincipalKind::System && seen.insert(p.id.clone()) {
                all.push(p.clone());
            }
        }
        for m in &self.messages {
            if m.author.kind != PrincipalKind::System && seen.insert(m.author.id.clone()) {
                all.push(m.author.clone());
            }
        }
        all.retain(|p| {
            if needle.is_empty() {
                return true;
            }
            p.handle.to_lowercase().contains(&needle)
                || p.display_name.to_lowercase().contains(&needle)
        });
        all.sort_by(|a, b| {
            let a_prefix = a.handle.to_lowercase().starts_with(&needle);
            let b_prefix = b.handle.to_lowercase().starts_with(&needle);
            b_prefix
                .cmp(&a_prefix)
                .then_with(|| a.handle.to_lowercase().cmp(&b.handle.to_lowercase()))
        });
        all.truncate(6);
        all
    }

    pub fn active_composer(&self) -> &ComposerState {
        if self.focus == FocusPane::InspectorComposer {
            &self.thread_composer
        } else {
            &self.composer
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerState {
        if self.focus == FocusPane::InspectorComposer {
            &mut self.thread_composer
        } else {
            &mut self.composer
        }
    }

    pub fn save_current_draft(&mut self) {
        if let Some(ch_id) = self.selected_channel_id.clone() {
            self.channel_drafts.insert(ch_id, self.composer.text.clone());
        }
        if let Some(root_id) = self.active_thread_root.as_ref().map(|m| m.id.clone()) {
            self.thread_drafts
                .insert(root_id, self.thread_composer.text.clone());
        }
    }

    pub fn restore_channel_draft(&mut self, channel_id: &ChannelId) {
        let draft = self
            .channel_drafts
            .get(channel_id)
            .cloned()
            .unwrap_or_default();
        self.composer.set_text(draft);
    }

    pub fn restore_thread_draft(&mut self, root_id: &MessageId) {
        let draft = self.thread_drafts.get(root_id).cloned().unwrap_or_default();
        self.thread_composer.set_text(draft);
    }

    pub fn thread_messages(&self) -> Vec<&MessageView> {
        let mut out = Vec::new();
        if let Some(ref root) = self.active_thread_root {
            out.push(root);
        }
        out.extend(self.thread_replies.iter());
        out
    }

    pub fn selected_message(&self) -> Option<&MessageView> {
        match self.focus {
            FocusPane::Inspector | FocusPane::InspectorComposer => match self.inspector {
                Some(InspectorKind::Thread) => {
                    let list = self.thread_messages();
                    let idx = self.thread_selected_idx?;
                    list.get(idx).copied()
                }
                Some(InspectorKind::Pins) => {
                    let idx = self.pins_selected_idx?;
                    self.pinned_messages.get(idx)
                }
                None => None,
            },
            _ => {
                let idx = self.selected_message_idx?;
                self.messages.get(idx)
            }
        }
    }

    pub fn quick_switcher_items(&self) -> Vec<QuickItem> {
        let Some(Modal::QuickSwitcher(ref qs)) = self.modal else {
            return Vec::new();
        };
        let needle = qs.query.trim().to_lowercase();
        let mut out = Vec::new();
        for entry in self.sidebar_entries() {
            match entry {
                SidebarEntry::Channel(ch) => {
                    let name = channel_display_name(&ch);
                    if needle.is_empty()
                        || name.to_lowercase().contains(&needle)
                        || ch.topic.to_lowercase().contains(&needle)
                    {
                        out.push(QuickItem::Channel(ch));
                    }
                }
                SidebarEntry::Direct {
                    channel,
                    principal,
                    label,
                    ..
                } => {
                    if needle.is_empty() || label.to_lowercase().contains(&needle) {
                        out.push(QuickItem::Direct {
                            label,
                            channel_id: channel.map(|c| c.id),
                            principal_id: principal.map(|p| p.id),
                        });
                    }
                }
            }
        }
        for hit in &qs.hits {
            out.push(QuickItem::SearchHit(hit.clone()));
        }
        out
    }

    pub fn active_channel_activity(&self) -> Option<String> {
        let selected_id = self.selected_channel_id.as_ref()?.to_string();
        if let Some((status, _)) = self.activities.get(&selected_id) {
            if !status.trim().is_empty() {
                return Some(status.clone());
            }
        }
        None
    }

    pub fn apply_activity(&mut self, principal_id: &PrincipalId, channel_id: &ChannelId, status: Option<String>) {
        let key = channel_id.to_string();
        match status.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(text) => {
                let actor = self
                    .handle_for_principal(principal_id)
                    .map(|h| format!("@{h}"))
                    .unwrap_or_else(|| "Agent".to_string());
                let formatted = if text.contains(" is ") || text.starts_with('@') {
                    text
                } else {
                    format!("{actor} is {text}")
                };
                self.activities.insert(key, (formatted, Instant::now()));
            }
            None => {
                self.activities.remove(&key);
            }
        }
    }

    pub fn handle_for_principal(&self, id: &PrincipalId) -> Option<String> {
        if let Some(ref me) = self.me {
            if &me.id == id {
                return Some(me.handle.clone());
            }
        }
        if let Some(a) = self.agents.iter().find(|a| &a.principal.id == id) {
            return Some(a.principal.handle.clone());
        }
        if let Some(p) = self.principals.iter().find(|p| &p.id == id) {
            return Some(p.handle.clone());
        }
        self.messages
            .iter()
            .rev()
            .find(|m| &m.author.id == id)
            .map(|m| m.author.handle.clone())
    }

    pub fn apply_event(&mut self, event: EventEnvelope) {
        match event.event_type.as_str() {
            "message.created" | "message.updated" => {
                if let Ok(msg) = serde_json::from_value::<MessageView>(event.payload) {
                    let is_new = event.event_type == "message.created";
                    self.upsert_message(msg, is_new, event.seq);
                }
            }
            "message.deleted" => {
                let message_id = event
                    .payload
                    .get("message_id")
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string);
                if let Some(mid) = message_id {
                    self.delete_message_by_id(&mid);
                }
            }
            "channel.created" => {
                if let Ok(ch) = serde_json::from_value::<ChannelView>(event.payload) {
                    self.upsert_channel(ch);
                }
            }
            "channel.member_joined" => {
                if let Some(ch) = event
                    .payload
                    .get("channel")
                    .cloned()
                    .and_then(|value| serde_json::from_value::<ChannelView>(value).ok())
                {
                    self.upsert_channel(ch);
                }
            }
            "principal.created" => {
                if let Ok(principal) = serde_json::from_value::<PrincipalView>(event.payload) {
                    self.upsert_principal(principal);
                }
            }
            "agent.created" => {
                if let Ok(agent) = serde_json::from_value::<AgentConfigView>(event.payload) {
                    self.upsert_agent(agent);
                }
            }
            "prompt.resolved" => {
                if let Ok(prompt) = serde_json::from_value::<InteractivePromptView>(event.payload) {
                    self.apply_prompt_resolved(prompt);
                }
            }
            _ => {}
        }
    }

    pub fn merge_directory(&mut self, snapshot: DirectorySnapshot) {
        if let Some(channels) = snapshot.channels {
            for channel in channels {
                self.upsert_channel(channel);
            }
        }
        if let Some(principals) = snapshot.principals {
            for principal in principals {
                self.upsert_principal(principal);
            }
        }
        if let Some(agents) = snapshot.agents {
            for agent in agents {
                self.upsert_agent(agent);
            }
        }
    }

    pub fn upsert_channel(&mut self, channel: ChannelView) {
        if let Some(existing) = self.channels.iter_mut().find(|c| c.id == channel.id) {
            *existing = channel;
        } else {
            self.channels.push(channel);
        }
    }

    pub fn upsert_principal(&mut self, principal: PrincipalView) {
        if let Some(existing) = self.principals.iter_mut().find(|p| p.id == principal.id) {
            *existing = principal;
        } else {
            self.principals.push(principal);
        }
    }

    pub fn upsert_agent(&mut self, agent: AgentConfigView) {
        self.upsert_principal(agent.principal.clone());
        if let Some(existing) = self.agents.iter_mut().find(|a| a.principal.id == agent.principal.id)
        {
            *existing = agent;
        } else {
            self.agents.push(agent);
        }
    }

    pub fn install_unread_snapshot(&mut self, channels: &[ChannelView], head_seq: i64) {
        self.unread_counts.clear();
        for channel in channels {
            if channel.unread_count == 0 {
                continue;
            }
            if self.selected_channel_id.as_ref() == Some(&channel.id) {
                continue;
            }
            self.unread_counts.insert(
                channel.id.clone(),
                usize::try_from(channel.unread_count).unwrap_or(usize::MAX),
            );
        }
        let bumps = std::mem::take(&mut self.unread_bumps);
        self.unread_applied_through = head_seq;
        self.unread_synced = true;
        for (channel_id, seq) in bumps {
            if seq > head_seq && self.selected_channel_id.as_ref() != Some(&channel_id) {
                *self.unread_counts.entry(channel_id.clone()).or_insert(0) += 1;
                self.unread_bumps.push((channel_id, seq));
            }
        }
    }

    pub fn clear_local_unread(&mut self, channel_id: &ChannelId) {
        self.unread_counts.remove(channel_id);
        self.unread_bumps.retain(|(id, _)| id != channel_id);
    }

    pub fn should_mark_open_channel_read(&self, event: &EventEnvelope) -> bool {
        if !self.unread_synced || event.event_type != "message.created" {
            return false;
        }
        if event.seq <= self.unread_applied_through {
            return false;
        }
        match (&self.selected_channel_id, &event.channel_id) {
            (Some(selected), Some(channel)) => selected == channel,
            _ => false,
        }
    }

    fn note_unread(&mut self, channel_id: ChannelId, event_seq: i64) {
        if !self.unread_synced || event_seq > self.unread_applied_through {
            self.unread_bumps.push((channel_id.clone(), event_seq));
        }
        if self.unread_synced && event_seq > self.unread_applied_through {
            *self.unread_counts.entry(channel_id).or_insert(0) += 1;
        }
    }

    pub fn upsert_message(&mut self, msg: MessageView, is_new: bool, event_seq: i64) {
        let is_open = self.selected_channel_id.as_ref() == Some(&msg.channel_id);
        let is_mine = self
            .me
            .as_ref()
            .map(|me| me.id == msg.author.id)
            .unwrap_or(false);
        if counts_as_unread(is_new, is_mine, is_open, msg.thread_root_id.is_some()) {
            self.note_unread(msg.channel_id.clone(), event_seq);
        }

        let selected_ch = self.selected_channel_id.as_ref();

        if let Some(ref root_id) = msg.thread_root_id {
            if let Some(parent) = self.messages.iter_mut().find(|m| &m.id == root_id) {
                if is_new {
                    parent.reply_count += 1;
                    parent.last_reply_at = Some(msg.created_at);
                }
            }
            if let Some(ref mut root) = self.active_thread_root {
                if &root.id == root_id {
                    if let Some(existing) = self.thread_replies.iter_mut().find(|r| r.id == msg.id)
                    {
                        *existing = msg.clone();
                    } else {
                        self.thread_replies.push(msg.clone());
                        self.thread_replies.sort_by_key(|m| (m.created_at, m.id.to_string()));
                    }
                    if is_new {
                        root.reply_count = self.thread_replies.len() as i64;
                        root.last_reply_at = Some(msg.created_at);
                    }
                }
            }
            return;
        }

        if selected_ch == Some(&msg.channel_id) {
            if let Some(existing) = self.messages.iter_mut().find(|m| m.id == msg.id) {
                *existing = msg.clone();
            } else {
                self.messages.push(msg.clone());
                self.messages.sort_by_key(|m| (m.created_at, m.id.to_string()));
            }
        }

        if let Some(ref mut root) = self.active_thread_root {
            if root.id == msg.id {
                *root = msg.clone();
            }
        }

        if let Some(pin) = self.pinned_messages.iter_mut().find(|m| m.id == msg.id) {
            *pin = msg;
        }
    }

    pub fn delete_message_by_id(&mut self, message_id: &str) {
        self.messages.retain(|m| m.id.as_str() != message_id);
        self.thread_replies.retain(|m| m.id.as_str() != message_id);
        self.pinned_messages.retain(|m| m.id.as_str() != message_id);
        self.pinned_ids.retain(|id| id.as_str() != message_id);
        if self
            .active_thread_root
            .as_ref()
            .map(|r| r.id.as_str() == message_id)
            .unwrap_or(false)
        {
            self.active_thread_root = None;
            self.thread_replies.clear();
            if self.inspector == Some(InspectorKind::Thread) {
                self.inspector = None;
                self.focus = FocusPane::Timeline;
            }
        }
        if let Some(idx) = self.selected_message_idx {
            if self.messages.is_empty() {
                self.selected_message_idx = None;
            } else if idx >= self.messages.len() {
                self.selected_message_idx = Some(self.messages.len() - 1);
            }
        }
        if self
            .pending_delete_id
            .as_ref()
            .map(|id| id.as_str() == message_id)
            .unwrap_or(false)
        {
            self.pending_delete_id = None;
        }
    }

    pub fn apply_prompt_resolved(&mut self, prompt: InteractivePromptView) {
        let Some(resolution) = prompt.resolution else {
            return;
        };
        let update_blocks = |blocks: &mut [MessageBlock]| {
            for block in blocks.iter_mut() {
                if let MessageBlock::InteractivePrompt {
                    prompt_id,
                    resolution: slot,
                    ..
                } = block
                {
                    if *prompt_id == prompt.id {
                        *slot = Some(resolution.clone());
                    }
                }
            }
        };
        for m in &mut self.messages {
            if m.id == prompt.message_id {
                update_blocks(&mut m.blocks);
            }
        }
        for m in &mut self.thread_replies {
            if m.id == prompt.message_id {
                update_blocks(&mut m.blocks);
            }
        }
        if let Some(ref mut root) = self.active_thread_root {
            if root.id == prompt.message_id {
                update_blocks(&mut root.blocks);
            }
        }
    }
}

pub fn counts_as_unread(
    is_new: bool,
    is_mine: bool,
    is_open_channel: bool,
    is_thread_reply: bool,
) -> bool {
    is_new && !is_mine && !is_open_channel && !is_thread_reply
}

pub fn channel_display_name(ch: &ChannelView) -> String {
    ch.name
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let raw = ch.id.as_str();
            format!("channel-{}", &raw[..raw.len().min(6)])
        })
}

pub fn channel_sort_rank(kind: ChannelKind) -> u8 {
    match kind {
        ChannelKind::Public => 0,
        ChannelKind::Private => 1,
        ChannelKind::Dm => 2,
        ChannelKind::GroupDm => 3,
    }
}

pub fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

pub fn format_timestamp_hm(millis: i64) -> String {
    if millis <= 0 {
        return "--:--".to_string();
    }
    let secs = millis / 1000;
    // Compute local HH:MM using POSIX libc localtime_r via minimal offset or UTC fallback.
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(secs);
    let local_offset = local_utc_offset_secs();
    let local_secs = secs + local_offset;
    let now_local = now_secs + local_offset;

    let day_secs = local_secs.rem_euclid(86_400);
    let hour = day_secs / 3600;
    let minute = (day_secs % 3600) / 60;

    let msg_day = local_secs.div_euclid(86_400);
    let today_day = now_local.div_euclid(86_400);

    if msg_day == today_day {
        format!("{hour:02}:{minute:02}")
    } else if msg_day + 1 == today_day {
        format!("Yesterday {hour:02}:{minute:02}")
    } else {
        let (y, m, d) = civil_from_days(msg_day);
        format!("{y:04}-{m:02}-{d:02} {hour:02}:{minute:02}")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MB {
        format!("{:.1} KB", bytes as f64 / KB)
    } else {
        format!("{:.1} MB", bytes as f64 / MB)
    }
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

#[cfg(unix)]
fn local_utc_offset_secs() -> i64 {
    // Query local timezone offset cleanly via std/env fallback without unsafe libc bindings.
    // On macOS/Linux, `date +%z` is cached once per process so timestamps match the user's clock.
    use std::sync::OnceLock;
    static OFFSET: OnceLock<i64> = OnceLock::new();
    *OFFSET.get_or_init(|| {
        let output = std::process::Command::new("date").arg("+%z").output().ok();
        let Some(out) = output else { return 0 };
        let text = String::from_utf8_lossy(&out.stdout);
        let trimmed = text.trim();
        if trimmed.len() == 5 {
            let sign: i64 = if trimmed.starts_with('-') { -1 } else { 1 };
            let hh: i64 = trimmed[1..3].parse().unwrap_or(0);
            let mm: i64 = trimmed[3..5].parse().unwrap_or(0);
            return sign * (hh * 3600 + mm * 60);
        }
        0
    })
}

#[cfg(not(unix))]
fn local_utc_offset_secs() -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(handle: &str) -> AgentConfigView {
        AgentConfigView {
            principal: PrincipalView {
                id: PrincipalId::new_agent(),
                kind: PrincipalKind::Agent,
                handle: handle.to_string(),
                display_name: handle.to_string(),
                avatar_url: None,
                bio: String::new(),
                owner_human_id: None,
                created_at: 0,
            },
            owner_human_id: PrincipalId::new_human(),
            description: String::new(),
            read_scope: AgentReadScope::AllPublic,
            invoke_policy: AgentInvokePolicy::Everyone,
            max_auto_turns: 4,
            is_active: true,
        }
    }

    fn channel(name: Option<&str>) -> ChannelView {
        ChannelView {
            id: ChannelId::new(),
            kind: ChannelKind::Public,
            name: name.map(str::to_string),
            topic: String::new(),
            description: String::new(),
            is_archived: false,
            is_member: true,
            created_by: PrincipalId::new_human(),
            created_at: 0,
            last_read_seq: 0,
            unread_count: 0,
        }
    }

    #[test]
    fn create_bot_uses_cli_defaults_and_rejects_a_blank_handle() {
        let mut form = AddBotForm::default();
        assert_eq!(form.invoke_policy, AgentInvokePolicy::Everyone);
        assert_eq!(form.create_submission().unwrap_err(), "Handle is required");

        form.handle = "  @Deploy  ".to_string();
        form.display_name = "   ".to_string();
        let submission = form.create_submission().unwrap();
        assert_eq!(submission.request.handle, "Deploy");
        assert_eq!(submission.request.display_name, None);
        assert_eq!(
            submission.request.invoke_policy,
            AgentInvokePolicy::Everyone
        );
        assert_eq!(submission.request.read_scope, AgentReadScope::AllPublic);
        assert!(submission.webhook_update().is_none());
    }

    #[test]
    fn invoke_policy_cycles_and_webhook_fields_are_optional() {
        let mut form = AddBotForm::default();
        form.cycle_policy();
        assert_eq!(form.invoke_policy, AgentInvokePolicy::OwnerOnly);
        form.cycle_policy();
        assert_eq!(form.invoke_policy, AgentInvokePolicy::Trusted);
        form.cycle_policy();
        assert_eq!(form.invoke_policy, AgentInvokePolicy::Everyone);

        assert_eq!(AddBotField::Handle.next(), AddBotField::DisplayName);
        assert_eq!(AddBotField::Handle.prev(), AddBotField::WebhookSecret);

        form.handle = "deploy".to_string();
        form.display_name = " Deploy bot ".to_string();
        form.webhook_url = " https://hooks.example/alting ".to_string();
        let submission = form.create_submission().unwrap();
        assert_eq!(
            submission.request.display_name.as_deref(),
            Some("Deploy bot")
        );
        let update = submission.webhook_update().unwrap();
        assert_eq!(
            update.webhook_url,
            Some(Some("https://hooks.example/alting".to_string()))
        );
        assert_eq!(update.webhook_secret, None);
        assert!(update.invoke_policy.is_none());

        form.webhook_url.clear();
        form.webhook_secret = " top-secret ".to_string();
        let secret_only = form.create_submission().unwrap().webhook_update().unwrap();
        assert_eq!(secret_only.webhook_url, None);
        assert_eq!(
            secret_only.webhook_secret,
            Some(Some("top-secret".to_string()))
        );
    }

    #[test]
    fn token_phase_keeps_the_token_when_a_later_error_arrives() {
        let mut modal = AddBotModal::show_token(
            "deploy".to_string(),
            "bot-token-once".to_string(),
            Some("server returned 403 (forbidden): only the bot's owner can update its configuration".to_string()),
        );
        modal.apply_server_error("server returned 500 (internal): unrelated".to_string());
        match modal {
            AddBotModal::Token {
                token,
                webhook_error,
                ..
            } => {
                assert_eq!(token, "bot-token-once");
                assert!(webhook_error.unwrap().contains("only the bot's owner"));
            }
            AddBotModal::Form(_) => panic!("token must stay visible"),
        }
    }

    #[test]
    fn server_error_returns_the_create_form() {
        let mut modal = AddBotModal::Form(AddBotForm {
            submitting: true,
            ..AddBotForm::default()
        });
        let message = "server returned 403 (forbidden): only human accounts can create bots";
        modal.apply_server_error(message.to_string());
        match modal {
            AddBotModal::Form(form) => {
                assert!(!form.submitting);
                assert_eq!(form.error.as_deref(), Some(message));
            }
            AddBotModal::Token { .. } => panic!("form stays open on create failure"),
        }
    }

    #[test]
    fn add_existing_bot_targets_the_selected_channel_member() {
        let mut form = AddBotForm {
            mode: AddBotMode::AddExisting,
            ..AddBotForm::default()
        };
        let agents = vec![agent("agy"), agent("deploy")];
        assert_eq!(
            form.add_existing(None, &agents).unwrap_err(),
            "Select a channel first"
        );
        assert_eq!(
            form.add_existing(Some(&channel(Some("general"))), &[])
                .unwrap_err(),
            "No bots yet. Create one first."
        );

        form.move_existing(1, agents.len());
        form.move_existing(1, agents.len());
        assert_eq!(form.existing_index, 0);
        form.move_existing(-1, agents.len());
        assert_eq!(form.existing_index, 1);

        let named = channel(Some("General"));
        let add = form.add_existing(Some(&named), &agents).unwrap();
        assert_eq!(add.channel_ref, "general");
        assert_eq!(add.principal_id, agents[1].principal.id);

        let unnamed = channel(None);
        let by_id = form.add_existing(Some(&unnamed), &agents).unwrap();
        assert_eq!(by_id.channel_ref, unnamed.id.as_str());
    }

    #[test]
    fn invite_link_is_the_server_join_url_and_keeps_the_server_error() {
        let link = InviteModal::from_code("http://127.0.0.1:8080/", "alt_inv_abc");
        match link {
            InviteModal::Link { url } => {
                assert_eq!(url, "http://127.0.0.1:8080/join/alt_inv_abc");
            }
            _ => panic!("invite result is the join link"),
        }
        let message =
            "server returned 403 (forbidden): only human accounts can create workspace invites";
        match InviteModal::fail(message) {
            InviteModal::Failed { message: got } => assert_eq!(got, message),
            _ => panic!("failed invite keeps the server message"),
        }
    }

    fn person(handle: &str) -> PrincipalView {
        PrincipalView {
            id: PrincipalId::new_human(),
            kind: PrincipalKind::Human,
            handle: handle.to_string(),
            display_name: handle.to_string(),
            avatar_url: None,
            bio: String::new(),
            owner_human_id: None,
            created_at: 0,
        }
    }

    fn message(channel_id: &ChannelId, author: &PrincipalView, body: &str) -> MessageView {
        MessageView {
            id: MessageId::new(),
            channel_id: channel_id.clone(),
            thread_root_id: None,
            author: author.clone(),
            client_nonce: None,
            body: body.to_string(),
            blocks: Vec::new(),
            reactions: Vec::new(),
            reply_count: 0,
            last_reply_at: None,
            edited_at: None,
            created_at: 1,
        }
    }

    fn created(seq: i64, msg: &MessageView) -> EventEnvelope {
        EventEnvelope {
            seq,
            event_type: "message.created".to_string(),
            channel_id: Some(msg.channel_id.clone()),
            thread_root_id: msg.thread_root_id.clone(),
            actor_id: msg.author.id.clone(),
            payload: serde_json::to_value(msg).unwrap(),
            created_at: msg.created_at,
        }
    }

    #[test]
    fn counts_as_unread_skips_own_open_and_thread_messages() {
        assert!(counts_as_unread(true, false, false, false));
        assert!(!counts_as_unread(false, false, false, false));
        assert!(!counts_as_unread(true, true, false, false));
        assert!(!counts_as_unread(true, false, true, false));
        assert!(!counts_as_unread(true, false, false, true));
    }

    #[test]
    fn replay_after_a_fresh_load_does_not_bring_read_messages_back() {
        let me = person("jesper");
        let alice = person("alice");
        let mut dm = channel(Some("@alice"));
        dm.kind = ChannelKind::Dm;
        dm.unread_count = 5;
        dm.last_read_seq = 0;
        let mut state = AppState::new("http://127.0.0.1".to_string());
        state.me = Some(me.clone());
        state.selected_channel_id = Some(ChannelId::new());

        for seq in 1..=5 {
            let msg = message(&dm.id, &alice, "ping");
            state.apply_event(created(seq, &msg));
        }
        assert!(state.unread_counts.is_empty());

        state.install_unread_snapshot(std::slice::from_ref(&dm), 5);
        assert_eq!(state.unread_counts.get(&dm.id).copied(), Some(5));

        for seq in 1..=5 {
            let msg = message(&dm.id, &alice, "ping");
            state.apply_event(created(seq, &msg));
        }
        assert_eq!(state.unread_counts.get(&dm.id).copied(), Some(5));

        let mine = message(&dm.id, &me, "mine");
        state.apply_event(created(6, &mine));
        assert_eq!(state.unread_counts.get(&dm.id).copied(), Some(5));

        let mut reply = message(&dm.id, &alice, "thread");
        reply.thread_root_id = Some(MessageId::new());
        state.apply_event(created(7, &reply));
        assert_eq!(state.unread_counts.get(&dm.id).copied(), Some(5));

        let live = message(&dm.id, &alice, "after");
        state.apply_event(created(8, &live));
        assert_eq!(state.unread_counts.get(&dm.id).copied(), Some(6));

        state.selected_channel_id = Some(dm.id.clone());
        let while_open = message(&dm.id, &alice, "looking");
        let open_event = created(9, &while_open);
        assert!(state.should_mark_open_channel_read(&open_event));
        state.apply_event(open_event);
        assert_eq!(state.unread_counts.get(&dm.id).copied(), Some(6));

        state.clear_local_unread(&dm.id);
        dm.unread_count = 0;
        dm.last_read_seq = 9;
        state.selected_channel_id = Some(ChannelId::new());
        state.install_unread_snapshot(std::slice::from_ref(&dm), 9);
        for seq in 1..=9 {
            let msg = message(&dm.id, &alice, "old");
            state.apply_event(created(seq, &msg));
        }
        assert_eq!(state.unread_counts.get(&dm.id).copied(), None);
    }

    fn sidebar_labels(state: &AppState) -> Vec<String> {
        state.sidebar_entries().into_iter().map(|entry| entry.label()).collect()
    }

    fn principal_created(seq: i64, actor: &PrincipalView, principal: &PrincipalView) -> EventEnvelope {
        EventEnvelope {
            seq,
            event_type: "principal.created".to_string(),
            channel_id: None,
            thread_root_id: None,
            actor_id: actor.id.clone(),
            payload: serde_json::to_value(principal).unwrap(),
            created_at: 1,
        }
    }

    #[test]
    fn directory_resync_merges_missed_people_and_keeps_later_joins() {
        let mut state = AppState::new("http://127.0.0.1".to_string());
        let me = person("jesper");
        state.me = Some(me.clone());
        state.principals = vec![me.clone()];

        let bob = person("bob");
        let mut ops = channel(Some("ops"));
        ops.kind = ChannelKind::Private;
        state.merge_directory(DirectorySnapshot {
            channels: Some(vec![ops]),
            agents: Some(vec![]),
            principals: Some(vec![me.clone(), bob.clone()]),
        });
        let after_resync = sidebar_labels(&state);
        assert!(
            after_resync.iter().any(|label| label == "@bob"),
            "person missed during disconnect missing after resync: {after_resync:?}"
        );
        assert!(
            after_resync.iter().any(|label| label == "ops"),
            "channel missed during disconnect missing after resync: {after_resync:?}"
        );

        let carol = person("carol");
        state.apply_event(principal_created(3, &me, &carol));
        let after_live = sidebar_labels(&state);
        assert!(
            after_live.iter().any(|label| label == "@carol"),
            "join after reconnect missing from sidebar: {after_live:?}"
        );

        state.merge_directory(DirectorySnapshot {
            channels: Some(vec![]),
            agents: Some(vec![]),
            principals: Some(vec![me.clone(), bob.clone()]),
        });
        let after_stale = sidebar_labels(&state);
        assert!(
            after_stale.iter().any(|label| label == "@carol"),
            "stale directory snapshot removed a live join: {after_stale:?}"
        );
        assert!(
            after_stale.iter().any(|label| label == "@bob"),
            "resync dropped a person who is still on the server: {after_stale:?}"
        );
        assert!(
            after_stale.iter().any(|label| label == "ops"),
            "stale directory snapshot removed a channel: {after_stale:?}"
        );
        assert_eq!(
            after_stale.iter().filter(|label| *label == "@carol").count(),
            1,
            "live join duplicated: {after_stale:?}"
        );
    }
}
