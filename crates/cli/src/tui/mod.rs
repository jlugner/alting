mod state;
mod ui;

use crate::config::{save_config, CliConfig};
use alting_core::AltingClient;
use alting_protocol::{
    AgentConfigView, BootstrapOwnerRequest, ChannelId, ChannelKind, ChannelView,
    CreateChannelRequest, CreateInviteRequest, EventEnvelope, ListMessagesQuery, LoginRequest,
    MessageBlock, MessageId, MessageView, PrincipalId, PrincipalView, PromptStyle, RegisterRequest,
    ResolvePromptRequest, SearchHit, SearchQuery, SendMessageRequest, ServerFrame,
    UpdateMessageRequest,
};
use clap::Args;
use crossterm::{
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, EventStream, KeyCode, KeyEvent, KeyModifiers,
        KeyboardEnhancementFlags, MouseButton,
        MouseEvent, MouseEventKind, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{
        disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement, EnterAlternateScreen,
        LeaveAlternateScreen,
    },
};
use futures_util::StreamExt;
use ratatui::{backend::CrosstermBackend, Terminal};
use state::{
    channel_display_name, AddBotField, AddBotForm, AddBotModal, AddBotMode, AddExistingBot,
    AppState, AuthMode, BotCreateSubmission, ConnectionState, CreateChannelField,
    CreateChannelModal, DirectorySnapshot, FocusPane, InspectorKind, InviteModal, LoginField,
    LoginModal, Modal, PromptResolveModal, QuickItem, QuickSwitcherModal, SidebarEntry,
    QUICK_EMOJIS,
};
use std::collections::HashSet;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TuiExit {
    Quit,
    Relaunch(PathBuf),
}

#[derive(Debug, Args, Default)]
pub struct TuiArgs {
    /// Initial channel name or ID to open (defaults to #general)
    #[arg(long, short = 'c')]
    pub channel: Option<String>,

    /// Invite link (`https://<server>/join/<code>`) or raw invite code to register a new account
    #[arg(long, value_name = "INVITE_URL_OR_CODE")]
    pub invite: Option<String>,

    /// Disable mouse wheel and click capture
    #[arg(long)]
    pub no_mouse: bool,
}

enum BackendMsg {
    AuthRequired(Option<String>),
    LoggedIn {
        client: AltingClient,
        server_url: String,
        me: PrincipalView,
    },
    LoginFailed(String),
    ClaimStatus {
        url: String,
        bootstrapped: bool,
    },
    BootstrapLoaded {
        me: PrincipalView,
        channels: Vec<ChannelView>,
        agents: Vec<AgentConfigView>,
        principals: Vec<PrincipalView>,
        head_seq: Option<i64>,
    },
    ChannelMessages {
        channel_id: ChannelId,
        messages: Vec<MessageView>,
        pinned_ids: HashSet<MessageId>,
    },
    ThreadLoaded {
        root: MessageView,
        replies: Vec<MessageView>,
    },
    PinsLoaded(Vec<MessageView>),
    SearchResults {
        query: String,
        hits: Vec<SearchHit>,
    },
    MessageUpserted(MessageView),
    MessageDeleted(String),
    ChannelOpened(ChannelView),
    PromptResolved(alting_protocol::InteractivePromptView),
    WsConnection(ConnectionState),
    WsEvent(EventEnvelope),
    WsActivity {
        principal_id: PrincipalId,
        channel_id: ChannelId,
        status: Option<String>,
    },
    WsResyncNeeded,
    DirectorySnapshot(DirectorySnapshot),
    AgentCreated {
        handle: String,
        token: String,
        webhook_error: Option<String>,
    },
    AgentAdded,
    InviteCode(String),
    Toast(String, bool),
    UpdateAvailable(Option<String>),
    UpdateLine(String),
    UpdateFinished {
        ok: bool,
        detail: String,
    },
    OpenerStarted,
}

/// Whether this process pushed kitty keyboard flags that are still active. Shared (not a
/// guard field) because the panic hook must pop them before leaving the alternate screen:
/// the kitty protocol keeps one flag stack per screen.
static KEYBOARD_ENHANCED: AtomicBool = AtomicBool::new(false);

const MODIFIED_ENTER_AND_SHIFTED_ALT: KeyboardEnhancementFlags =
    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        .union(KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS);

fn pop_keyboard_enhancement() {
    if KEYBOARD_ENHANCED.swap(false, Ordering::SeqCst) {
        let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    }
}

struct TerminalGuard {
    mouse_enabled: bool,
    focus_enabled: bool,
    restore_screen: bool,
}

impl TerminalGuard {
    fn enter(enable_mouse: bool) -> io::Result<Self> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)?;
        if enable_mouse {
            execute!(stdout, EnableMouseCapture)?;
        }
        if matches!(supports_keyboard_enhancement(), Ok(true)) {
            execute!(
                stdout,
                PushKeyboardEnhancementFlags(MODIFIED_ENTER_AND_SHIFTED_ALT)
            )?;
            KEYBOARD_ENHANCED.store(true, Ordering::SeqCst);
        }
        let focus_enabled = execute!(stdout, EnableFocusChange).is_ok();
        Ok(Self {
            mouse_enabled: enable_mouse,
            focus_enabled,
            restore_screen: true,
        })
    }

    fn handoff_to_relaunch(&mut self) {
        self.restore_screen = false;
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        if self.mouse_enabled {
            let _ = execute!(stdout, DisableMouseCapture);
        }
        pop_keyboard_enhancement();
        if self.focus_enabled {
            let _ = execute!(stdout, DisableFocusChange);
        }
        let _ = execute!(stdout, DisableBracketedPaste);
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if !self.restore_screen {
            return;
        }
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        if self.mouse_enabled {
            let _ = execute!(stdout, DisableMouseCapture);
        }
        pop_keyboard_enhancement();
        if self.focus_enabled {
            let _ = execute!(stdout, DisableFocusChange);
        }
        let _ = execute!(stdout, DisableBracketedPaste, LeaveAlternateScreen);
    }
}

pub async fn run_tui(
    initial_client: AltingClient,
    server_url: String,
    has_token: bool,
    cfg_path: PathBuf,
    mut cfg: CliConfig,
    args: TuiArgs,
) -> Result<TuiExit, Box<dyn std::error::Error>> {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        pop_keyboard_enhancement();
        let _ = execute!(
            io::stdout(),
            DisableMouseCapture,
            DisableFocusChange,
            DisableBracketedPaste,
            LeaveAlternateScreen
        );
        default_hook(info);
    }));

    let mut guard = TerminalGuard::enter(!args.no_mouse)?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let mut state = AppState::new(server_url.clone());
    let mut client = initial_client;
    let initial_channel = args.channel.clone();

    let (tx, mut rx) = mpsc::unbounded_channel::<BackendMsg>();
    let (ws_stop_tx, ws_stop_rx) = watch::channel(false);
    let mut ws_handle: Option<tokio::task::JoinHandle<()>> = None;

    if let Some(ref invite_arg) = args.invite {
        state.connection = ConnectionState::Disconnected;
        let (target_url, invite_code) =
            if let Some(parsed) = crate::invite_link::parse_invite_link(invite_arg) {
                (parsed.server_url, parsed.invite_code)
            } else {
                (server_url.clone(), invite_arg.trim().to_string())
            };
        state.server_url = target_url.clone();
        state.modal = Some(Modal::Login(LoginModal::for_invite(
            target_url,
            invite_code,
        )));
    } else if has_token {
        spawn_bootstrap(client.clone(), tx.clone());
        ws_handle = Some(spawn_ws_loop(
            client.clone(),
            tx.clone(),
            ws_stop_rx.clone(),
        ));
    } else {
        state.connection = ConnectionState::Disconnected;
        let modal = if let Some(parsed) = crate::invite_link::parse_invite_link(&server_url) {
            state.server_url = parsed.server_url.clone();
            LoginModal::for_invite(parsed.server_url, parsed.invite_code)
        } else {
            LoginModal::new(server_url.clone(), cfg.username.clone())
        };
        state.modal = Some(Modal::Login(modal));
    }

    if let Some(Modal::Login(form)) = state.modal.as_ref() {
        spawn_claim_probe(form.url.clone(), tx.clone());
    }

    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut full_repaint = false;
    spawn_update_checker(tx.clone());

    loop {
        state.expire_ephemeral();
        if full_repaint {
            terminal.clear()?;
            full_repaint = false;
        }
        terminal.draw(|f| ui::draw(f, &mut state))?;

        if state.should_quit {
            break;
        }

        tokio::select! {
            _ = tick.tick() => {
                if state.update.as_mut().is_some_and(|session| session.tick()) {
                    state.should_quit = true;
                }
            }
            maybe_msg = rx.recv() => {
                if let Some(msg) = maybe_msg {
                    if handle_backend_msg(
                        msg,
                        &mut state,
                        &mut client,
                        &tx,
                        &ws_stop_rx,
                        &mut ws_handle,
                        &initial_channel,
                        &cfg_path,
                        &mut cfg,
                    ) {
                        full_repaint = true;
                    }
                }
            }
            maybe_ev = events.next() => {
                match maybe_ev {
                    Some(Ok(Event::Key(key))) => {
                        handle_key_event(key, &mut state, &client, &tx, &cfg_path, &mut cfg);
                    }
                    Some(Ok(Event::Mouse(mouse))) => {
                        handle_mouse_event(mouse, &mut state, &client, &tx);
                    }
                    Some(Ok(Event::Paste(text))) => {
                        handle_paste_event(&text, &mut state);
                    }
                    Some(Ok(Event::Resize(w, h))) => {
                        state.update_terminal_size(w, h);
                    }
                    Some(Ok(Event::FocusGained)) => {
                        full_repaint = true;
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) | None => break,
                }
            }
        }
    }

    let _ = ws_stop_tx.send(true);
    if let Some(h) = ws_handle {
        h.abort();
    }
    let relaunch = state.update.as_ref().and_then(|session| {
        session
            .relaunch_due(std::time::Instant::now())
            .then(|| session.relaunch_exe.clone())
    });
    drop(terminal);
    if let Some(exe) = relaunch {
        guard.handoff_to_relaunch();
        return Ok(TuiExit::Relaunch(exe));
    }
    Ok(TuiExit::Quit)
}

#[allow(clippy::too_many_arguments)]
fn handle_backend_msg(
    msg: BackendMsg,
    state: &mut AppState,
    client: &mut AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
    ws_stop_rx: &watch::Receiver<bool>,
    ws_handle: &mut Option<tokio::task::JoinHandle<()>>,
    initial_channel: &Option<String>,
    cfg_path: &PathBuf,
    cfg: &mut CliConfig,
) -> bool {
    match msg {
        BackendMsg::AuthRequired(reason) => {
            state.connection = ConnectionState::Disconnected;
            let mut modal = LoginModal::new(state.server_url.clone(), cfg.username.clone());
            modal.error = reason;
            spawn_claim_probe(modal.url.clone(), tx.clone());
            state.modal = Some(Modal::Login(modal));
        }
        BackendMsg::LoggedIn {
            client: new_client,
            server_url,
            me,
        } => {
            *client = new_client;
            state.server_url = server_url;
            state.me = Some(me);
            state.modal = None;
            state.connection = ConnectionState::Connecting;
            state.set_toast("Signed in", false);
            if let Some(h) = ws_handle.take() {
                h.abort();
            }
            spawn_bootstrap(client.clone(), tx.clone());
            *ws_handle = Some(spawn_ws_loop(
                client.clone(),
                tx.clone(),
                ws_stop_rx.clone(),
            ));
        }
        BackendMsg::LoginFailed(err) => {
            if let Some(Modal::Login(ref mut form)) = state.modal {
                form.submitting = false;
                form.error = Some(form.sign_in_failure_message(&err));
            }
        }
        BackendMsg::ClaimStatus { url, bootstrapped } => {
            if let Some(Modal::Login(ref mut form)) = state.modal {
                if form.url.trim() == url.trim() {
                    form.server_bootstrapped = Some(bootstrapped);
                    if form.error.as_deref() == Some("invalid username or password") {
                        form.error =
                            Some(form.sign_in_failure_message("invalid username or password"));
                    }
                }
            }
        }
        BackendMsg::BootstrapLoaded {
            me,
            channels,
            agents,
            principals,
            head_seq,
        } => {
            state.me = Some(me);
            if let Some(head_seq) = head_seq {
                state.install_unread_snapshot(&channels, head_seq);
            }
            state.channels = channels;
            state.agents = agents;
            state.principals = principals;

            if state.selected_channel_id.is_none() {
                let target = pick_initial_channel(&state.channels, initial_channel.as_deref());
                if let Some(ch_id) = target {
                    select_channel_and_load(state, client, tx, ch_id);
                }
            } else {
                state.sync_sidebar_index_to_channel();
            }
        }
        BackendMsg::ChannelMessages {
            channel_id,
            messages,
            pinned_ids,
        } => {
            if state.selected_channel_id.as_ref() == Some(&channel_id) {
                state.messages = messages;
                state.pinned_ids = pinned_ids;
                state.scroll_from_bottom = 0;
                if let Some(idx) = state.selected_message_idx {
                    if state.messages.is_empty() {
                        state.selected_message_idx = None;
                    } else if idx >= state.messages.len() {
                        state.selected_message_idx = Some(state.messages.len() - 1);
                    }
                }
            }
        }
        BackendMsg::ThreadLoaded { root, replies } => {
            let root_id = root.id.clone();
            state.active_thread_root = Some(root);
            state.thread_replies = replies;
            state.inspector = Some(InspectorKind::Thread);
            state.thread_scroll_from_bottom = 0;
            state.restore_thread_draft(&root_id);
        }
        BackendMsg::PinsLoaded(pins) => {
            state.pinned_ids = pins.iter().map(|m| m.id.clone()).collect();
            state.pinned_messages = pins;
        }
        BackendMsg::SearchResults { query, hits } => {
            if let Some(Modal::QuickSwitcher(ref mut qs)) = state.modal {
                if qs.query.trim() == query {
                    qs.hits = hits;
                    qs.searching = false;
                }
            }
        }
        BackendMsg::MessageUpserted(m) => {
            state.upsert_message(m, false, 0);
        }
        BackendMsg::MessageDeleted(id) => {
            state.delete_message_by_id(&id);
        }
        BackendMsg::ChannelOpened(ch) => {
            let ch_id = ch.id.clone();
            state.upsert_channel(ch);
            if matches!(state.modal, Some(Modal::CreateChannel(_))) {
                state.modal = None;
            }
            select_channel_and_load(state, client, tx, ch_id);
        }
        BackendMsg::PromptResolved(prompt) => {
            state.apply_prompt_resolved(prompt);
            if matches!(state.modal, Some(Modal::PromptResolve(_))) {
                state.modal = None;
            }
            state.set_toast("Prompt resolved", false);
        }
        BackendMsg::WsConnection(conn) => {
            state.connection = conn;
        }
        BackendMsg::WsEvent(ev) => {
            let mark_read = state.should_mark_open_channel_read(&ev);
            state.apply_event(ev);
            if mark_read {
                if let Some(channel_id) = state.selected_channel_id.clone() {
                    spawn_mark_channel_read(client.clone(), channel_id, tx.clone());
                }
            }
        }
        BackendMsg::WsActivity {
            principal_id,
            channel_id,
            status,
        } => {
            state.apply_activity(&principal_id, &channel_id, status);
        }
        BackendMsg::WsResyncNeeded => {
            spawn_bootstrap(client.clone(), tx.clone());
            if let Some(ch_id) = state.selected_channel_id.clone() {
                spawn_load_channel(client.clone(), ch_id, tx.clone());
            }
        }
        BackendMsg::DirectorySnapshot(snapshot) => {
            state.merge_directory(snapshot);
            state.sync_sidebar_index_to_channel();
        }
        BackendMsg::AgentCreated {
            handle,
            token,
            webhook_error,
        } => {
            state.modal = Some(Modal::AddBot(AddBotModal::show_token(
                handle,
                token,
                webhook_error,
            )));
            spawn_bootstrap(client.clone(), tx.clone());
        }
        BackendMsg::AgentAdded => {
            state.modal = None;
            state.set_toast("Bot added to channel", false);
            spawn_bootstrap(client.clone(), tx.clone());
        }
        BackendMsg::InviteCode(code) => {
            state.modal = Some(Modal::Invite(InviteModal::from_code(
                &state.server_url,
                &code,
            )));
        }
        BackendMsg::Toast(msg, is_err) => {
            if is_err {
                match &mut state.modal {
                    Some(Modal::CreateChannel(form)) => {
                        form.submitting = false;
                        form.error = Some(msg.clone());
                    }
                    Some(Modal::PromptResolve(prompt)) => {
                        prompt.submitting = false;
                        prompt.error = Some(msg.clone());
                    }
                    Some(Modal::AddBot(modal)) => modal.apply_server_error(msg.clone()),
                    Some(Modal::Invite(invite)) if matches!(invite, InviteModal::Working) => {
                        *invite = InviteModal::fail(msg.clone());
                    }
                    _ => {}
                }
            }
            state.set_toast(msg, is_err);
        }
        BackendMsg::UpdateAvailable(tag) => {
            state.available_update = tag;
        }
        BackendMsg::UpdateLine(line) => {
            if let Some(session) = state.update.as_mut() {
                session.push_line(line);
            }
        }
        BackendMsg::UpdateFinished { ok, detail } => {
            if let Some(session) = state.update.as_mut() {
                session.finish(ok, detail);
            }
        }
        BackendMsg::OpenerStarted => return true,
    }
    let _ = (cfg_path, cfg);
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeySurface {
    Navigate,
    Composer,
    LoginField,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CtrlU {
    Update,
    KillLineToStart,
    ClearField,
}

fn is_ctrl_u(key: &KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('u') | KeyCode::Char('U'))
        && key.modifiers.contains(KeyModifiers::CONTROL)
}

fn ctrl_u_action(surface: KeySurface, update_available: bool) -> CtrlU {
    if update_available || surface == KeySurface::Navigate {
        CtrlU::Update
    } else {
        match surface {
            KeySurface::Composer => CtrlU::KillLineToStart,
            KeySurface::LoginField => CtrlU::ClearField,
            KeySurface::Navigate => CtrlU::Update,
        }
    }
}

fn relaunch_exe_path() -> io::Result<PathBuf> {
    std::env::current_exe().map(crate::strip_deleted_exe_suffix)
}

fn request_in_app_update(state: &mut AppState, tx: &mpsc::UnboundedSender<BackendMsg>) {
    if state
        .update
        .as_ref()
        .is_some_and(|session| !session.is_failed())
    {
        state.modal = Some(Modal::Update);
        return;
    }
    let exe = match relaunch_exe_path() {
        Ok(path) => path,
        Err(err) => {
            state.update = Some(crate::self_update::UpdateSession::failed_immediate(
                PathBuf::new(),
                err.to_string(),
            ));
            state.modal = Some(Modal::Update);
            return;
        }
    };
    state.update = Some(crate::self_update::UpdateSession::start(exe));
    state.modal = Some(Modal::Update);
    spawn_installer(tx.clone());
}

fn spawn_installer(tx: mpsc::UnboundedSender<BackendMsg>) {
    tokio::spawn(async move {
        let invocation = match crate::self_update::installer_invocation(None, false) {
            Ok(invocation) => invocation,
            Err(err) => {
                let _ = tx.send(BackendMsg::UpdateFinished {
                    ok: false,
                    detail: err,
                });
                return;
            }
        };
        let mut command = tokio::process::Command::new(invocation.program);
        command
            .args(&invocation.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                let _ = tx.send(BackendMsg::UpdateFinished {
                    ok: false,
                    detail: err.to_string(),
                });
                return;
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let out_tx = tx.clone();
        let err_tx = tx.clone();
        let stdout_task = tokio::spawn(async move {
            if let Some(stdout) = stdout {
                forward_installer_lines(stdout, out_tx).await;
            }
        });
        let stderr_task = tokio::spawn(async move {
            if let Some(stderr) = stderr {
                forward_installer_lines(stderr, err_tx).await;
            }
        });
        let status = child.wait().await;
        let _ = stdout_task.await;
        let _ = stderr_task.await;
        let finished = match status {
            Ok(status) if status.success() => BackendMsg::UpdateFinished {
                ok: true,
                detail: String::new(),
            },
            Ok(status) => BackendMsg::UpdateFinished {
                ok: false,
                detail: format!("update failed with status {status}"),
            },
            Err(err) => BackendMsg::UpdateFinished {
                ok: false,
                detail: err.to_string(),
            },
        };
        let _ = tx.send(finished);
    });
}

async fn forward_installer_lines(
    reader: impl tokio::io::AsyncRead + Unpin,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if tx.send(BackendMsg::UpdateLine(line)).is_err() {
            break;
        }
    }
}

fn spawn_update_checker(tx: mpsc::UnboundedSender<BackendMsg>) {
    if crate::update_check::checks_disabled(std::env::var("ALTING_NO_UPDATE_CHECK").ok().as_deref())
    {
        return;
    }
    tokio::spawn(async move {
        match crate::update_check::check_release(env!("CARGO_PKG_VERSION")).await {
            crate::update_check::ReleaseCheck::Newer(tag) => {
                let _ = tx.send(BackendMsg::UpdateAvailable(Some(tag)));
            }
            crate::update_check::ReleaseCheck::Current => {
                let _ = tx.send(BackendMsg::UpdateAvailable(None));
            }
            crate::update_check::ReleaseCheck::Unavailable => {}
        }
    });
}

fn handle_key_event(
    key: KeyEvent,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
    cfg_path: &PathBuf,
    cfg: &mut CliConfig,
) {
    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('q'))
    {
        state.should_quit = true;
        return;
    }

    if state.modal.is_some() {
        handle_modal_key(key, state, client, tx, cfg_path, cfg);
        return;
    }

    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('k') {
        state.modal = Some(Modal::QuickSwitcher(QuickSwitcherModal::default()));
        return;
    }
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('b') {
        state.toggle_sidebar();
        return;
    }
    if key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Up {
        cycle_channel(state, client, tx, -1);
        return;
    }
    if key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Down {
        cycle_channel(state, client, tx, 1);
        return;
    }

    match state.focus {
        FocusPane::Composer | FocusPane::InspectorComposer => {
            handle_composer_key(key, state, client, tx);
        }
        FocusPane::Sidebar => {
            handle_sidebar_key(key, state, client, tx);
        }
        FocusPane::Timeline => {
            handle_timeline_key(key, state, client, tx);
        }
        FocusPane::Inspector => {
            handle_inspector_key(key, state, client, tx);
        }
    }
}

fn handle_composer_key(
    key: KeyEvent,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    let is_thread = state.focus == FocusPane::InspectorComposer;
    let active_mention = state.active_composer().active_mention();
    let mention_candidates = active_mention
        .as_ref()
        .map(|(_, _, q)| state.mention_candidates(q))
        .unwrap_or_default();
    let has_mentions = !mention_candidates.is_empty();

    match key.code {
        KeyCode::Esc => {
            if has_mentions {
                if let Some((start, end, _)) = active_mention {
                    let token = state.active_composer().text[start..end].to_string();
                    state.active_composer_mut().dismissed_mention = Some(token);
                }
                return;
            }
            if state.editing_message_id.is_some() {
                state.editing_message_id = None;
                state.composer.clear();
                state.focus = FocusPane::Timeline;
                return;
            }
            state.focus = if is_thread {
                if state.thread_selected_idx.is_none() && !state.thread_messages().is_empty() {
                    state.thread_selected_idx = Some(state.thread_messages().len() - 1);
                }
                FocusPane::Inspector
            } else {
                if state.selected_message_idx.is_none() && !state.messages.is_empty() {
                    state.selected_message_idx = Some(state.messages.len() - 1);
                }
                FocusPane::Timeline
            };
        }
        KeyCode::Up => {
            if has_mentions {
                let len = mention_candidates.len();
                let c = state.active_composer_mut();
                c.mention_index = (c.mention_index + len - 1) % len;
                return;
            }
            if state.active_composer().is_cursor_on_top_line() && state.editing_message_id.is_none()
            {
                if is_thread {
                    let count = state.thread_messages().len();
                    if count > 0 {
                        state.thread_selected_idx = Some(count - 1);
                        state.focus = FocusPane::Inspector;
                    }
                } else if !state.messages.is_empty() {
                    state.selected_message_idx = Some(state.messages.len() - 1);
                    state.focus = FocusPane::Timeline;
                }
            }
        }
        KeyCode::Down => {
            if has_mentions {
                let len = mention_candidates.len();
                let c = state.active_composer_mut();
                c.mention_index = (c.mention_index + 1) % len;
            }
        }
        KeyCode::Tab => {
            if has_mentions {
                let idx = state.active_composer().mention_index % mention_candidates.len();
                let handle = mention_candidates[idx].handle.clone();
                state.active_composer_mut().apply_mention(&handle);
            }
        }
        KeyCode::Enter => {
            if key.modifiers.contains(KeyModifiers::SHIFT)
                || key.modifiers.contains(KeyModifiers::ALT)
            {
                state.active_composer_mut().insert_char('\n');
                return;
            }
            if has_mentions {
                let idx = state.active_composer().mention_index % mention_candidates.len();
                let handle = mention_candidates[idx].handle.clone();
                state.active_composer_mut().apply_mention(&handle);
                return;
            }
            submit_composer(state, client, tx, is_thread);
        }
        KeyCode::Backspace => state.active_composer_mut().backspace(),
        KeyCode::Delete => state.active_composer_mut().delete_forward(),
        KeyCode::Left => state.active_composer_mut().move_left(),
        KeyCode::Right => state.active_composer_mut().move_right(),
        KeyCode::Home => state.active_composer_mut().move_home(),
        KeyCode::End => state.active_composer_mut().move_end(),
        KeyCode::Char('u') | KeyCode::Char('U')
            if key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            match ctrl_u_action(KeySurface::Composer, state.available_update.is_some()) {
                CtrlU::Update => request_in_app_update(state, tx),
                CtrlU::KillLineToStart | CtrlU::ClearField => {
                    state.active_composer_mut().kill_to_start();
                }
            }
        }
        KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            state.active_composer_mut().move_home();
        }
        KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            state.active_composer_mut().move_end();
        }
        KeyCode::Char('j') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            state.active_composer_mut().insert_char('\n');
        }
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            state.active_composer_mut().insert_char(c);
        }
        _ => {}
    }
}

fn handle_sidebar_key(
    key: KeyEvent,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    let entries = state.sidebar_entries();
    match key.code {
        KeyCode::Char('q') => state.should_quit = true,
        KeyCode::Char('u') | KeyCode::Char('U')
            if key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            request_in_app_update(state, tx);
        }
        KeyCode::Char('U') => request_in_app_update(state, tx),
        KeyCode::Char('?') => state.modal = Some(Modal::Help),
        KeyCode::Char('/') => {
            state.modal = Some(Modal::QuickSwitcher(QuickSwitcherModal::default()))
        }
        KeyCode::Char('c') => {
            state.modal = Some(Modal::CreateChannel(CreateChannelModal::default()))
        }
        KeyCode::Char('b') => {
            state.modal = Some(Modal::AddBot(AddBotModal::Form(AddBotForm::default())))
        }
        KeyCode::Char('n') => open_invite(state, client, tx),
        KeyCode::Char('j') | KeyCode::Down => {
            if !entries.is_empty() {
                state.sidebar_index = (state.sidebar_index + 1).min(entries.len() - 1);
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            state.sidebar_index = state.sidebar_index.saturating_sub(1);
        }
        KeyCode::Enter => {
            if let Some(entry) = entries.get(state.sidebar_index) {
                activate_sidebar_entry(entry, state, client, tx);
            }
        }
        KeyCode::Char('l') | KeyCode::Right | KeyCode::Esc => {
            if state.is_compact {
                state.sidebar_visible = false;
            }
            state.focus = FocusPane::Timeline;
        }
        KeyCode::Char('i') => {
            if state.is_compact {
                state.sidebar_visible = false;
            }
            state.focus = FocusPane::Composer;
        }
        _ => {}
    }
}

fn handle_timeline_key(
    key: KeyEvent,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    match key.code {
        KeyCode::Char('q') => state.should_quit = true,
        KeyCode::Char('u') | KeyCode::Char('U')
            if key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            request_in_app_update(state, tx);
        }
        KeyCode::Char('U') => request_in_app_update(state, tx),
        KeyCode::Char('?') => state.modal = Some(Modal::Help),
        KeyCode::Char('/') => {
            state.modal = Some(Modal::QuickSwitcher(QuickSwitcherModal::default()))
        }
        KeyCode::Char('c') => {
            state.modal = Some(Modal::CreateChannel(CreateChannelModal::default()))
        }
        KeyCode::Char('b') => {
            state.modal = Some(Modal::AddBot(AddBotModal::Form(AddBotForm::default())))
        }
        KeyCode::Char('n') => open_invite(state, client, tx),
        KeyCode::Char('i') => {
            state.pending_delete_id = None;
            state.selected_message_idx = None;
            state.focus = FocusPane::Composer;
        }
        KeyCode::Char('h') | KeyCode::Left => {
            state.pending_delete_id = None;
            if !state.sidebar_visible {
                state.sidebar_visible = true;
            }
            state.sync_sidebar_index_to_channel();
            state.focus = FocusPane::Sidebar;
        }
        KeyCode::Char('l') | KeyCode::Right => {
            if state.inspector.is_some() {
                state.pending_delete_id = None;
                state.focus = FocusPane::Inspector;
            }
        }
        KeyCode::Char('k') | KeyCode::Up => {
            state.pending_delete_id = None;
            if state.messages.is_empty() {
                return;
            }
            state.selected_message_idx = match state.selected_message_idx {
                Some(idx) => Some(idx.saturating_sub(1)),
                None => Some(state.messages.len() - 1),
            };
        }
        KeyCode::Char('j') | KeyCode::Down => {
            state.pending_delete_id = None;
            if state.messages.is_empty() {
                state.focus = FocusPane::Composer;
                return;
            }
            match state.selected_message_idx {
                Some(idx) if idx + 1 < state.messages.len() => {
                    state.selected_message_idx = Some(idx + 1);
                }
                _ => {
                    state.selected_message_idx = None;
                    state.scroll_from_bottom = 0;
                    state.focus = FocusPane::Composer;
                }
            }
        }
        KeyCode::Char('g') => {
            if !state.messages.is_empty() {
                state.selected_message_idx = Some(0);
            }
        }
        KeyCode::Char('G') => {
            if !state.messages.is_empty() {
                state.selected_message_idx = Some(state.messages.len() - 1);
                state.scroll_from_bottom = 0;
            }
        }
        KeyCode::PageUp => {
            state.scroll_from_bottom = state.scroll_from_bottom.saturating_add(10);
        }
        KeyCode::PageDown => {
            state.scroll_from_bottom = state.scroll_from_bottom.saturating_sub(10);
        }
        KeyCode::Char('P') => {
            toggle_pins_drawer(state, client, tx);
        }
        KeyCode::Esc => {
            if state.pending_delete_id.is_some() {
                state.pending_delete_id = None;
            } else if state.selected_message_idx.is_some() {
                state.selected_message_idx = None;
                state.focus = FocusPane::Composer;
            } else if state.inspector.is_some() {
                state.inspector = None;
                state.active_thread_root = None;
                state.thread_replies.clear();
            }
        }
        _ => handle_selected_message_action(key, state, client, tx),
    }
}

fn handle_inspector_key(
    key: KeyEvent,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    match key.code {
        KeyCode::Char('q') => state.should_quit = true,
        KeyCode::Char('u') | KeyCode::Char('U')
            if key.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            request_in_app_update(state, tx);
        }
        KeyCode::Char('U') => request_in_app_update(state, tx),
        KeyCode::Char('?') => state.modal = Some(Modal::Help),
        KeyCode::Char('h') | KeyCode::Left => {
            state.pending_delete_id = None;
            state.focus = FocusPane::Timeline;
        }
        KeyCode::Esc => {
            state.pending_delete_id = None;
            state.inspector = None;
            state.active_thread_root = None;
            state.thread_replies.clear();
            state.focus = FocusPane::Timeline;
        }
        KeyCode::Char('i') if state.inspector == Some(InspectorKind::Thread) => {
            state.pending_delete_id = None;
            state.focus = FocusPane::InspectorComposer;
        }
        KeyCode::Char('k') | KeyCode::Up => {
            state.pending_delete_id = None;
            match state.inspector {
                Some(InspectorKind::Thread) => {
                    let count = state.thread_messages().len();
                    if count > 0 {
                        state.thread_selected_idx = Some(
                            state
                                .thread_selected_idx
                                .map(|i| i.saturating_sub(1))
                                .unwrap_or(count - 1),
                        );
                    }
                }
                Some(InspectorKind::Pins) => {
                    let count = state.pinned_messages.len();
                    if count > 0 {
                        state.pins_selected_idx = Some(
                            state
                                .pins_selected_idx
                                .map(|i| i.saturating_sub(1))
                                .unwrap_or(count - 1),
                        );
                    }
                }
                None => {}
            }
        }
        KeyCode::Char('j') | KeyCode::Down => {
            state.pending_delete_id = None;
            match state.inspector {
                Some(InspectorKind::Thread) => {
                    let count = state.thread_messages().len();
                    match state.thread_selected_idx {
                        Some(idx) if idx + 1 < count => state.thread_selected_idx = Some(idx + 1),
                        _ => {
                            state.thread_selected_idx = None;
                            state.focus = FocusPane::InspectorComposer;
                        }
                    }
                }
                Some(InspectorKind::Pins) => {
                    let count = state.pinned_messages.len();
                    if count > 0 {
                        let next = state
                            .pins_selected_idx
                            .map(|i| (i + 1).min(count - 1))
                            .unwrap_or(0);
                        state.pins_selected_idx = Some(next);
                    }
                }
                None => {}
            }
        }
        _ => handle_selected_message_action(key, state, client, tx),
    }
}

fn handle_selected_message_action(
    key: KeyEvent,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    let Some(selected) = state.selected_message().cloned() else {
        return;
    };
    let my_id = state.me.as_ref().map(|m| m.id.clone());

    match key.code {
        KeyCode::Char('r') | KeyCode::Char('t') | KeyCode::Enter => {
            if state.pending_delete_id.as_ref() == Some(&selected.id) {
                spawn_delete_message(client.clone(), selected.id.clone(), tx.clone());
                state.pending_delete_id = None;
                return;
            }
            if state.inspector == Some(InspectorKind::Thread) && state.focus == FocusPane::Inspector
            {
                state.focus = FocusPane::InspectorComposer;
            } else {
                let root_id = selected
                    .thread_root_id
                    .clone()
                    .unwrap_or_else(|| selected.id.clone());
                spawn_load_thread(client.clone(), root_id, tx.clone());
                state.inspector = Some(InspectorKind::Thread);
                state.focus = FocusPane::InspectorComposer;
            }
        }
        KeyCode::Char('e') => {
            if my_id.as_ref() == Some(&selected.author.id) {
                state.pending_delete_id = None;
                state.editing_message_id = Some(selected.id.clone());
                state.composer.set_text(selected.body.clone());
                state.focus = FocusPane::Composer;
            } else {
                state.set_toast("You can only edit your own messages", true);
            }
        }
        KeyCode::Char('d') | KeyCode::Backspace => {
            if my_id.as_ref() != Some(&selected.author.id) {
                state.set_toast("You can only delete your own messages", true);
                return;
            }
            if state.pending_delete_id.as_ref() == Some(&selected.id) {
                spawn_delete_message(client.clone(), selected.id.clone(), tx.clone());
                state.pending_delete_id = None;
            } else {
                state.pending_delete_id = Some(selected.id.clone());
            }
        }
        KeyCode::Char('p') => {
            let currently_pinned = state.pinned_ids.contains(&selected.id);
            if currently_pinned {
                state.pinned_ids.remove(&selected.id);
            } else {
                state.pinned_ids.insert(selected.id.clone());
            }
            spawn_toggle_pin(
                client.clone(),
                selected.id.clone(),
                !currently_pinned,
                tx.clone(),
            );
        }
        KeyCode::Char(d @ ('1' | '2' | '3' | '4')) => {
            let idx = (d as u8 - b'1') as usize;
            let emoji = QUICK_EMOJIS[idx];
            let reacted = my_id
                .as_ref()
                .map(|me| {
                    selected
                        .reactions
                        .iter()
                        .any(|r| r.emoji == emoji && r.principal_ids.contains(me))
                })
                .unwrap_or(false);
            spawn_toggle_reaction(
                client.clone(),
                selected.id.clone(),
                emoji.to_string(),
                !reacted,
                tx.clone(),
            );
        }
        KeyCode::Char('a') => {
            for block in &selected.blocks {
                if let MessageBlock::InteractivePrompt {
                    prompt_id,
                    question,
                    style,
                    options,
                    allow_comment,
                    resolution,
                    ..
                } = block
                {
                    if resolution.is_none() && !options.is_empty() {
                        let mut initial = HashSet::new();
                        initial.insert(options[0].id.clone());
                        state.modal = Some(Modal::PromptResolve(PromptResolveModal {
                            prompt_id: prompt_id.clone(),
                            question: question.clone(),
                            style: *style,
                            options: options.clone(),
                            allow_comment: *allow_comment,
                            cursor: 0,
                            selected: initial,
                            comment: String::new(),
                            editing_comment: false,
                            submitting: false,
                            error: None,
                        }));
                        return;
                    }
                }
            }
            state.selected_message_idx = None;
            state.focus = FocusPane::Composer;
        }
        KeyCode::Char('o') => {
            for block in &selected.blocks {
                if let MessageBlock::AttachmentRef {
                    attachment_id,
                    filename,
                    ..
                } = block
                {
                    spawn_open_attachment(
                        client.clone(),
                        attachment_id.to_string(),
                        filename.clone(),
                        tx.clone(),
                    );
                    state.set_toast(format!("Opening {filename}…"), false);
                    return;
                }
            }
            state.set_toast("No attachment on selected message", true);
        }
        _ => {}
    }
}

fn handle_modal_key(
    key: KeyEvent,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
    cfg_path: &PathBuf,
    cfg: &mut CliConfig,
) {
    let Some(modal) = state.modal.take() else {
        return;
    };

    match modal {
        Modal::Help => {
            if !matches!(
                key.code,
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::Enter
            ) {
                state.modal = Some(Modal::Help);
            }
        }
        Modal::Update => {
            let failed = state
                .update
                .as_ref()
                .is_some_and(|session| session.is_failed());
            if failed && matches!(key.code, KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter) {
                state.update = None;
            } else {
                state.modal = Some(Modal::Update);
            }
        }
        Modal::Login(mut form) => {
            if key.code == KeyCode::Esc {
                state.should_quit = true;
                return;
            }
            if !form.submitting {
                match key.code {
                    KeyCode::Left => form.cycle_mode(false),
                    KeyCode::Right => form.cycle_mode(true),
                    KeyCode::Char('t') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        form.toggle_mode();
                    }
                    KeyCode::Tab | KeyCode::Down => {
                        let leaving_url = form.active_field == LoginField::Url;
                        if leaving_url && form.apply_invite_link_if_present() {
                            spawn_claim_probe(form.url.clone(), tx.clone());
                            state.modal = Some(Modal::Login(form));
                            return;
                        }
                        form.next_field();
                        if leaving_url {
                            spawn_claim_probe(form.url.clone(), tx.clone());
                        }
                    }
                    KeyCode::BackTab | KeyCode::Up => form.prev_field(),
                    KeyCode::Char('u') | KeyCode::Char('U')
                        if key.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        match ctrl_u_action(
                            KeySurface::LoginField,
                            state.available_update.is_some(),
                        ) {
                            CtrlU::Update => {
                                request_in_app_update(state, tx);
                                return;
                            }
                            CtrlU::ClearField | CtrlU::KillLineToStart => {
                                form.active_value_mut().clear();
                            }
                        }
                    }
                    KeyCode::Backspace => {
                        form.active_value_mut().pop();
                    }
                    KeyCode::Enter => {
                        if form.apply_invite_link_if_present() {
                            spawn_claim_probe(form.url.clone(), tx.clone());
                            state.modal = Some(Modal::Login(form));
                            return;
                        }
                        spawn_claim_probe(form.url.clone(), tx.clone());
                        if let Some(block) = form.submit_block() {
                            form.error = Some(block.to_string());
                        } else {
                            form.submitting = true;
                            form.error = None;
                            let display_name = form.display_name.trim().to_string();
                            let display_name = if display_name.is_empty() {
                                None
                            } else {
                                Some(display_name)
                            };
                            match form.mode {
                                AuthMode::SignIn => {
                                    spawn_login(
                                        form.url.trim().to_string(),
                                        form.username.trim().to_string(),
                                        form.password.clone(),
                                        cfg_path.clone(),
                                        cfg.clone(),
                                        tx.clone(),
                                    );
                                }
                                AuthMode::Register => {
                                    spawn_register(
                                        form.url.trim().to_string(),
                                        form.invite_code.trim().to_string(),
                                        form.username.trim().to_string(),
                                        display_name,
                                        form.password.clone(),
                                        cfg_path.clone(),
                                        cfg.clone(),
                                        tx.clone(),
                                    );
                                }
                                AuthMode::CreateOwner => {
                                    spawn_create_owner(
                                        form.url.trim().to_string(),
                                        form.username.trim().to_string(),
                                        display_name,
                                        form.password.clone(),
                                        cfg_path.clone(),
                                        cfg.clone(),
                                        tx.clone(),
                                    );
                                }
                            }
                        }
                    }
                    KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        form.active_value_mut().push(c);
                    }
                    _ => {}
                }
            }
            state.modal = Some(Modal::Login(form));
        }
        Modal::QuickSwitcher(mut qs) => {
            if key.code == KeyCode::Esc {
                return;
            }
            let mut should_search = false;
            match key.code {
                KeyCode::Down | KeyCode::Tab => {
                    state.modal = Some(Modal::QuickSwitcher(qs));
                    let count = state.quick_switcher_items().len();
                    if let Some(Modal::QuickSwitcher(ref mut m)) = state.modal {
                        if count > 0 {
                            m.selected = (m.selected + 1) % count;
                        }
                    }
                    return;
                }
                KeyCode::Up | KeyCode::BackTab => {
                    state.modal = Some(Modal::QuickSwitcher(qs));
                    let count = state.quick_switcher_items().len();
                    if let Some(Modal::QuickSwitcher(ref mut m)) = state.modal {
                        if count > 0 {
                            m.selected = (m.selected + count - 1) % count;
                        }
                    }
                    return;
                }
                KeyCode::Enter => {
                    state.modal = Some(Modal::QuickSwitcher(qs));
                    let items = state.quick_switcher_items();
                    let sel = match &state.modal {
                        Some(Modal::QuickSwitcher(m)) => {
                            m.selected.min(items.len().saturating_sub(1))
                        }
                        _ => 0,
                    };
                    state.modal = None;
                    if let Some(item) = items.get(sel) {
                        match item {
                            QuickItem::Channel(ch) => {
                                select_channel_and_load(state, client, tx, ch.id.clone());
                            }
                            QuickItem::Direct {
                                channel_id,
                                principal_id,
                                ..
                            } => {
                                if let Some(cid) = channel_id {
                                    select_channel_and_load(state, client, tx, cid.clone());
                                } else if let Some(pid) = principal_id {
                                    spawn_open_dm(client.clone(), pid.to_string(), tx.clone());
                                }
                            }
                            QuickItem::SearchHit(hit) => {
                                select_channel_and_load(
                                    state,
                                    client,
                                    tx,
                                    hit.message.channel_id.clone(),
                                );
                                if let Some(ref root) = hit.message.thread_root_id {
                                    spawn_load_thread(client.clone(), root.clone(), tx.clone());
                                }
                            }
                        }
                    }
                    return;
                }
                KeyCode::Backspace => {
                    qs.query.pop();
                    qs.selected = 0;
                    should_search = true;
                }
                KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                    qs.query.push(c);
                    qs.selected = 0;
                    should_search = true;
                }
                _ => {}
            }
            if should_search {
                let q = qs.query.trim().to_string();
                if q.len() >= 2 {
                    qs.searching = true;
                    spawn_search(client.clone(), q, tx.clone());
                } else {
                    qs.hits.clear();
                    qs.searching = false;
                }
            }
            state.modal = Some(Modal::QuickSwitcher(qs));
        }
        Modal::CreateChannel(mut form) => {
            if key.code == KeyCode::Esc {
                return;
            }
            if !form.submitting {
                match key.code {
                    KeyCode::Tab | KeyCode::Down => {
                        form.active_field = match form.active_field {
                            CreateChannelField::Name => CreateChannelField::Topic,
                            CreateChannelField::Topic => CreateChannelField::Private,
                            CreateChannelField::Private => CreateChannelField::Name,
                        };
                    }
                    KeyCode::BackTab | KeyCode::Up => {
                        form.active_field = match form.active_field {
                            CreateChannelField::Name => CreateChannelField::Private,
                            CreateChannelField::Topic => CreateChannelField::Name,
                            CreateChannelField::Private => CreateChannelField::Topic,
                        };
                    }
                    KeyCode::Char(' ') if form.active_field == CreateChannelField::Private => {
                        form.is_private = !form.is_private;
                    }
                    KeyCode::Backspace => match form.active_field {
                        CreateChannelField::Name => {
                            form.name.pop();
                        }
                        CreateChannelField::Topic => {
                            form.topic.pop();
                        }
                        CreateChannelField::Private => {}
                    },
                    KeyCode::Enter => {
                        let clean = form.name.trim().trim_start_matches('#').to_lowercase();
                        if clean.is_empty() {
                            form.error = Some("Channel name is required".to_string());
                        } else {
                            form.submitting = true;
                            form.error = None;
                            spawn_create_channel(
                                client.clone(),
                                clean,
                                form.is_private,
                                form.topic.trim().to_string(),
                                tx.clone(),
                            );
                        }
                    }
                    KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                        match form.active_field {
                            CreateChannelField::Name => form.name.push(c),
                            CreateChannelField::Topic => form.topic.push(c),
                            CreateChannelField::Private => {}
                        }
                    }
                    _ => {}
                }
            }
            state.modal = Some(Modal::CreateChannel(form));
        }
        Modal::PromptResolve(mut p) => {
            if key.code == KeyCode::Esc {
                return;
            }
            if !p.submitting {
                match key.code {
                    KeyCode::Tab if p.allow_comment => {
                        p.editing_comment = !p.editing_comment;
                    }
                    KeyCode::Char('j') | KeyCode::Down if !p.editing_comment => {
                        if !p.options.is_empty() {
                            p.cursor = (p.cursor + 1) % p.options.len();
                        }
                    }
                    KeyCode::Char('k') | KeyCode::Up if !p.editing_comment => {
                        if !p.options.is_empty() {
                            p.cursor = (p.cursor + p.options.len() - 1) % p.options.len();
                        }
                    }
                    KeyCode::Char(' ') if !p.editing_comment => {
                        if let Some(opt) = p.options.get(p.cursor) {
                            if p.style == PromptStyle::MultiSelect {
                                if !p.selected.remove(&opt.id) {
                                    p.selected.insert(opt.id.clone());
                                }
                            } else {
                                p.selected.clear();
                                p.selected.insert(opt.id.clone());
                            }
                        }
                    }
                    KeyCode::Backspace if p.editing_comment => {
                        p.comment.pop();
                    }
                    KeyCode::Char(c)
                        if p.editing_comment && !key.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        p.comment.push(c);
                    }
                    KeyCode::Enter => {
                        let chosen: Vec<String> = p
                            .options
                            .iter()
                            .filter(|o| p.selected.contains(&o.id))
                            .map(|o| o.id.clone())
                            .collect();
                        if chosen.is_empty() {
                            p.error = Some("Select at least one option".to_string());
                        } else {
                            p.submitting = true;
                            p.error = None;
                            let comment = p.comment.trim().to_string();
                            spawn_resolve_prompt(
                                client.clone(),
                                p.prompt_id.clone(),
                                chosen,
                                if comment.is_empty() {
                                    None
                                } else {
                                    Some(comment)
                                },
                                tx.clone(),
                            );
                        }
                    }
                    _ => {}
                }
            }
            state.modal = Some(Modal::PromptResolve(p));
        }
        modal @ Modal::AddBot(AddBotModal::Token { .. }) => {
            if !matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                state.modal = Some(modal);
            }
        }
        Modal::AddBot(AddBotModal::Form(mut form)) => {
            if key.code == KeyCode::Esc {
                return;
            }
            if !form.submitting {
                let agent_count = state.agents.len();
                match key.code {
                    KeyCode::Left => form.set_mode(AddBotMode::Create),
                    KeyCode::Right => form.set_mode(AddBotMode::AddExisting),
                    KeyCode::Tab | KeyCode::Down if form.mode == AddBotMode::Create => {
                        form.active_field = form.active_field.next();
                    }
                    KeyCode::BackTab | KeyCode::Up if form.mode == AddBotMode::Create => {
                        form.active_field = form.active_field.prev();
                    }
                    KeyCode::Down | KeyCode::Char('j') if form.mode == AddBotMode::AddExisting => {
                        form.move_existing(1, agent_count);
                    }
                    KeyCode::Up | KeyCode::Char('k') if form.mode == AddBotMode::AddExisting => {
                        form.move_existing(-1, agent_count);
                    }
                    KeyCode::Char(' ')
                        if form.mode == AddBotMode::Create
                            && form.active_field == AddBotField::InvokePolicy =>
                    {
                        form.cycle_policy();
                    }
                    KeyCode::Backspace => {
                        if let Some(value) = form.text_field_mut() {
                            value.pop();
                        }
                    }
                    KeyCode::Enter => match form.mode {
                        AddBotMode::Create => match form.create_submission() {
                            Ok(submission) => {
                                form.submitting = true;
                                form.error = None;
                                spawn_create_agent(client.clone(), submission, tx.clone());
                            }
                            Err(err) => form.error = Some(err),
                        },
                        AddBotMode::AddExisting => {
                            match form.add_existing(state.selected_channel(), &state.agents) {
                                Ok(add) => {
                                    form.submitting = true;
                                    form.error = None;
                                    spawn_add_existing_bot(client.clone(), add, tx.clone());
                                }
                                Err(err) => form.error = Some(err),
                            }
                        }
                    },
                    KeyCode::Char(c)
                        if form.mode == AddBotMode::Create
                            && !key.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        if let Some(value) = form.text_field_mut() {
                            value.push(c);
                        }
                    }
                    _ => {}
                }
            }
            state.modal = Some(Modal::AddBot(AddBotModal::Form(form)));
        }
        Modal::Invite(invite) => match key.code {
            KeyCode::Char('c') | KeyCode::Char('C') => {
                if let InviteModal::Link { url } = &invite {
                    match crate::clipboard::write_osc52(url) {
                        Ok(()) => state.set_toast("invite link copied", false),
                        Err(_) => state.set_toast("could not copy invite link", true),
                    }
                }
                state.modal = Some(Modal::Invite(invite));
            }
            KeyCode::Esc | KeyCode::Char('q') => {}
            KeyCode::Enter if matches!(invite, InviteModal::Link { .. }) => {}
            KeyCode::Enter if matches!(invite, InviteModal::Failed { .. }) => {
                open_invite(state, client, tx);
            }
            _ => state.modal = Some(Modal::Invite(invite)),
        },
    }
}

fn handle_paste_event(raw: &str, state: &mut AppState) {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let single_line = normalized.replace('\n', " ");

    if let Some(modal) = state.modal.as_mut() {
        match modal {
            Modal::Login(form) if !form.submitting => {
                let pasted = single_line.trim();
                if let Some(parsed) = crate::invite_link::parse_invite_link(pasted) {
                    form.url = parsed.server_url;
                    form.invite_code = parsed.invite_code;
                    form.mode = AuthMode::Register;
                    form.error = None;
                    form.active_field = LoginField::Username;
                } else {
                    form.active_value_mut().push_str(pasted);
                    if form.active_field == LoginField::Url {
                        form.apply_invite_link_if_present();
                    }
                }
            }
            Modal::QuickSwitcher(q) => {
                q.query.push_str(single_line.trim());
                q.selected = 0;
            }
            Modal::CreateChannel(c) if !c.submitting => match c.active_field {
                CreateChannelField::Name => c.name.push_str(single_line.trim()),
                CreateChannelField::Topic => c.topic.push_str(&single_line),
                CreateChannelField::Private => {}
            },
            Modal::AddBot(AddBotModal::Form(form))
                if !form.submitting && form.mode == AddBotMode::Create =>
            {
                if let Some(value) = form.text_field_mut() {
                    value.push_str(single_line.trim());
                }
            }
            Modal::PromptResolve(p) if !p.submitting && p.editing_comment => {
                p.comment.push_str(&single_line);
            }
            _ => {}
        }
        return;
    }

    if state.focus == FocusPane::InspectorComposer
        || (state.focus == FocusPane::Inspector && state.inspector == Some(InspectorKind::Thread))
    {
        state.focus = FocusPane::InspectorComposer;
        state.thread_composer.insert_str(&normalized);
    } else {
        state.focus = FocusPane::Composer;
        state.composer.insert_str(&normalized);
    }
}

fn handle_mouse_event(
    mouse: MouseEvent,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    if state.modal.is_some() {
        return;
    }
    let col = mouse.column;
    let row = mouse.row;

    match mouse.kind {
        MouseEventKind::ScrollUp => {
            if rect_contains(state.inspector_rect, col, row) {
                state.thread_scroll_from_bottom = state.thread_scroll_from_bottom.saturating_add(3);
            } else {
                state.scroll_from_bottom = state.scroll_from_bottom.saturating_add(3);
            }
        }
        MouseEventKind::ScrollDown => {
            if rect_contains(state.inspector_rect, col, row) {
                state.thread_scroll_from_bottom = state.thread_scroll_from_bottom.saturating_sub(3);
            } else {
                state.scroll_from_bottom = state.scroll_from_bottom.saturating_sub(3);
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if rect_contains(state.sidebar_rect, col, row) {
                let rel_y = row.saturating_sub(state.sidebar_rect.y + 2) as usize;
                if let Some(entry_idx) = map_sidebar_row_to_entry(state, rel_y) {
                    state.sidebar_index = entry_idx;
                    let entries = state.sidebar_entries();
                    if let Some(entry) = entries.get(entry_idx) {
                        activate_sidebar_entry(entry, state, client, tx);
                    }
                }
            } else if rect_contains(state.composer_rect, col, row) {
                state.focus = FocusPane::Composer;
            } else if rect_contains(state.inspector_rect, col, row) {
                state.focus = FocusPane::Inspector;
            } else if rect_contains(state.timeline_rect, col, row) {
                state.focus = FocusPane::Timeline;
            }
        }
        _ => {}
    }
}

fn map_sidebar_row_to_entry(state: &AppState, rel_y: usize) -> Option<usize> {
    let entries = state.sidebar_entries();
    let mut y = 0usize;
    let mut shown_ch = false;
    let mut shown_dm = false;
    for (idx, entry) in entries.iter().enumerate() {
        if entry.is_channel() && !shown_ch {
            shown_ch = true;
            y += 1;
        } else if !entry.is_channel() && !shown_dm {
            shown_dm = true;
            if shown_ch {
                y += 1;
            }
            y += 1;
        }
        if y == rel_y {
            return Some(idx);
        }
        y += 1;
    }
    None
}

fn rect_contains(r: ratatui::layout::Rect, col: u16, row: u16) -> bool {
    r.width > 0
        && r.height > 0
        && col >= r.x
        && col < r.x + r.width
        && row >= r.y
        && row < r.y + r.height
}

fn activate_sidebar_entry(
    entry: &SidebarEntry,
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    if state.is_compact {
        state.sidebar_visible = false;
    }
    match entry {
        SidebarEntry::Channel(ch) => {
            select_channel_and_load(state, client, tx, ch.id.clone());
        }
        SidebarEntry::Direct {
            channel, principal, ..
        } => {
            if let Some(ch) = channel {
                select_channel_and_load(state, client, tx, ch.id.clone());
            } else if let Some(p) = principal {
                spawn_open_dm(client.clone(), p.id.to_string(), tx.clone());
            }
        }
    }
}

fn select_channel_and_load(
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
    channel_id: ChannelId,
) {
    state.save_current_draft();
    state.selected_channel_id = Some(channel_id.clone());
    state.clear_local_unread(&channel_id);
    spawn_mark_channel_read(client.clone(), channel_id.clone(), tx.clone());
    state.messages.clear();
    state.selected_message_idx = None;
    state.scroll_from_bottom = 0;
    state.editing_message_id = None;
    state.pending_delete_id = None;
    state.restore_channel_draft(&channel_id);
    state.sync_sidebar_index_to_channel();
    state.focus = FocusPane::Composer;
    spawn_load_channel(client.clone(), channel_id, tx.clone());
}

fn cycle_channel(
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
    delta: isize,
) {
    let entries = state.sidebar_entries();
    if entries.is_empty() {
        return;
    }
    let cur = state
        .selected_channel_id
        .as_ref()
        .and_then(|id| entries.iter().position(|e| e.channel_id() == Some(id)))
        .unwrap_or(state.sidebar_index.min(entries.len() - 1));
    let next = ((cur as isize + delta).rem_euclid(entries.len() as isize)) as usize;
    state.sidebar_index = next;
    activate_sidebar_entry(&entries[next], state, client, tx);
}

fn toggle_pins_drawer(
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    if state.inspector == Some(InspectorKind::Pins) {
        state.inspector = None;
        state.focus = FocusPane::Timeline;
    } else if let Some(ch_id) = state.selected_channel_id.clone() {
        state.inspector = Some(InspectorKind::Pins);
        state.pins_selected_idx = Some(0);
        state.focus = FocusPane::Inspector;
        spawn_load_pins(client.clone(), ch_id, tx.clone());
    }
}

fn submit_composer(
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
    is_thread: bool,
) {
    let body = if is_thread {
        state.thread_composer.text.trim().to_string()
    } else {
        state.composer.text.trim().to_string()
    };
    if body.is_empty() {
        return;
    }

    if !is_thread {
        if let Some(edit_id) = state.editing_message_id.take() {
            state.composer.clear();
            state.focus = FocusPane::Timeline;
            spawn_edit_message(client.clone(), edit_id, body, tx.clone());
            return;
        }
    }

    let Some(channel_id) = state.selected_channel_id.clone() else {
        return;
    };
    let thread_root_id = if is_thread {
        state.active_thread_root.as_ref().map(|r| r.id.clone())
    } else {
        None
    };

    if is_thread {
        state.thread_composer.clear();
        if let Some(ref root) = thread_root_id {
            state.thread_drafts.remove(root);
        }
    } else {
        state.composer.clear();
        state.channel_drafts.remove(&channel_id);
        state.scroll_from_bottom = 0;
    }

    spawn_send_message(client.clone(), channel_id, thread_root_id, body, tx.clone());
}

fn pick_initial_channel(channels: &[ChannelView], preferred: Option<&str>) -> Option<ChannelId> {
    if let Some(pref) = preferred {
        let clean = pref.trim().trim_start_matches('#');
        if let Some(found) = channels
            .iter()
            .find(|c| c.id.as_str() == clean || channel_display_name(c).eq_ignore_ascii_case(clean))
        {
            return Some(found.id.clone());
        }
    }
    channels
        .iter()
        .find(|c| !c.is_archived && channel_display_name(c) == "general")
        .or_else(|| channels.iter().find(|c| !c.is_archived))
        .map(|c| c.id.clone())
}

fn spawn_bootstrap(client: AltingClient, tx: mpsc::UnboundedSender<BackendMsg>) {
    tokio::spawn(async move {
        let me = match client.me().await {
            Ok(res) => res.principal,
            Err(err) => {
                let _ = tx.send(BackendMsg::AuthRequired(Some(err.to_string())));
                return;
            }
        };
        let listed = client.list_channels().await.ok();
        let head_seq = listed.as_ref().map(|listed| listed.head_seq);
        let channels = listed.map(|listed| listed.channels).unwrap_or_default();
        let agents = client
            .list_agents()
            .await
            .map(|r| r.agents)
            .unwrap_or_default();
        let principals = client
            .list_principals()
            .await
            .map(|r| r.principals)
            .unwrap_or_default();

        let _ = tx.send(BackendMsg::BootstrapLoaded {
            me,
            channels,
            agents,
            principals,
            head_seq,
        });
    });
}

struct WelcomeFollowUp {
    last_seq: i64,
    resync_directory: bool,
}

fn follow_up_welcome(last_seq: i64, _head_seq: i64) -> WelcomeFollowUp {
    WelcomeFollowUp {
        last_seq,
        resync_directory: true,
    }
}

fn spawn_directory_sync(client: AltingClient, tx: mpsc::UnboundedSender<BackendMsg>) {
    tokio::spawn(async move {
        let channels = client
            .list_channels()
            .await
            .ok()
            .map(|listed| listed.channels);
        let agents = client.list_agents().await.ok().map(|listed| listed.agents);
        let principals = client
            .list_principals()
            .await
            .ok()
            .map(|listed| listed.principals);
        if channels.is_none() && agents.is_none() && principals.is_none() {
            return;
        }
        let _ = tx.send(BackendMsg::DirectorySnapshot(DirectorySnapshot {
            channels,
            agents,
            principals,
        }));
    });
}

fn spawn_ws_loop(
    client: AltingClient,
    tx: mpsc::UnboundedSender<BackendMsg>,
    mut stop_rx: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_seq = 0i64;
        let mut attempt = 0u32;

        loop {
            if *stop_rx.borrow() {
                return;
            }
            let _ = tx.send(BackendMsg::WsConnection(if attempt == 0 {
                ConnectionState::Connecting
            } else {
                ConnectionState::Reconnecting
            }));

            match client.connect_ws(last_seq).await {
                Ok(mut ws) => {
                    attempt = 0;
                    let _ = tx.send(BackendMsg::WsConnection(ConnectionState::Connected));
                    loop {
                        tokio::select! {
                            _ = stop_rx.changed() => {
                                let _ = ws.close().await;
                                return;
                            }
                            frame = ws.next_frame() => {
                                match frame {
                                    Ok(Some(ServerFrame::Welcome {
                                        head_seq,
                                        client_release,
                                        ..
                                    })) => {
                                        let follow = follow_up_welcome(last_seq, head_seq);
                                        last_seq = follow.last_seq;
                                        if follow.resync_directory {
                                            spawn_directory_sync(client.clone(), tx.clone());
                                        }
                                        let hint = crate::update_check::hint_from_announced_release(
                                            env!("CARGO_PKG_VERSION"),
                                            client_release.as_deref(),
                                        );
                                        if client_release.is_some()
                                            && tx.send(BackendMsg::UpdateAvailable(hint)).is_err()
                                        {
                                            break;
                                        }
                                    }
                                    Ok(Some(ServerFrame::CaughtUp { head_seq })) => {
                                        last_seq = last_seq.max(head_seq);
                                    }
                                    Ok(Some(ServerFrame::Event { event })) => {
                                        last_seq = last_seq.max(event.seq);
                                        let _ = tx.send(BackendMsg::WsEvent(event));
                                    }
                                    Ok(Some(ServerFrame::Activity { principal_id, channel_id, status, .. })) => {
                                        let _ = tx.send(BackendMsg::WsActivity { principal_id, channel_id, status });
                                    }
                                    Ok(Some(ServerFrame::ResyncRequired { head_seq })) => {
                                        last_seq = last_seq.max(head_seq);
                                        let _ = tx.send(BackendMsg::WsResyncNeeded);
                                    }
                                    Ok(Some(ServerFrame::ClientReleaseAvailable { tag })) => {
                                        let hint = crate::update_check::hint_from_announced_release(
                                            env!("CARGO_PKG_VERSION"),
                                            Some(&tag),
                                        );
                                        if tx.send(BackendMsg::UpdateAvailable(hint)).is_err() {
                                            break;
                                        }
                                    }
                                    Ok(Some(_)) => {}
                                    Ok(None) | Err(_) => break,
                                }
                            }
                        }
                    }
                }
                Err(_) => {}
            }

            let delay_ms = alting_core::reconnect_delay_ms(attempt);
            attempt = attempt.saturating_add(1);
            let _ = tx.send(BackendMsg::WsConnection(ConnectionState::Reconnecting));
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
                _ = stop_rx.changed() => return,
            }
        }
    })
}

fn spawn_mark_channel_read(
    client: AltingClient,
    channel_id: ChannelId,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        if let Err(err) = client.mark_channel_read(channel_id.as_str()).await {
            let _ = tx.send(BackendMsg::Toast(format!("Mark read failed: {err}"), true));
        }
    });
}

fn spawn_load_channel(
    client: AltingClient,
    channel_id: ChannelId,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        let msgs = client
            .list_messages(
                channel_id.as_str(),
                &ListMessagesQuery {
                    limit: Some(80),
                    before: None,
                    thread_root_id: None,
                },
            )
            .await;
        let pins = client
            .list_pins(channel_id.as_str())
            .await
            .map(|r| r.pins.into_iter().map(|m| m.id).collect())
            .unwrap_or_default();
        match msgs {
            Ok(res) => {
                let _ = tx.send(BackendMsg::ChannelMessages {
                    channel_id,
                    messages: res.messages,
                    pinned_ids: pins,
                });
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Load failed: {err}"), true));
            }
        }
    });
}

fn spawn_load_thread(
    client: AltingClient,
    root_id: MessageId,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client.get_thread(&root_id, Some(200)).await {
            Ok(res) => {
                let _ = tx.send(BackendMsg::ThreadLoaded {
                    root: res.root_message,
                    replies: res.replies,
                });
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Thread failed: {err}"), true));
            }
        }
    });
}

fn spawn_load_pins(
    client: AltingClient,
    channel_id: ChannelId,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client.list_pins(channel_id.as_str()).await {
            Ok(res) => {
                let _ = tx.send(BackendMsg::PinsLoaded(res.pins));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Pins failed: {err}"), true));
            }
        }
    });
}

fn spawn_send_message(
    client: AltingClient,
    channel_id: ChannelId,
    thread_root_id: Option<MessageId>,
    body: String,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client
            .send_message(
                channel_id.as_str(),
                &SendMessageRequest {
                    body,
                    thread_root_id,
                    client_nonce: Some(ulid::Ulid::new().to_string()),
                    blocks: Vec::new(),
                },
            )
            .await
        {
            Ok(msg) => {
                let _ = tx.send(BackendMsg::MessageUpserted(msg));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Send failed: {err}"), true));
            }
        }
    });
}

fn spawn_edit_message(
    client: AltingClient,
    message_id: MessageId,
    body: String,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client
            .update_message(
                &message_id,
                &UpdateMessageRequest {
                    body: Some(body),
                    blocks: None,
                },
            )
            .await
        {
            Ok(msg) => {
                let _ = tx.send(BackendMsg::MessageUpserted(msg));
                let _ = tx.send(BackendMsg::Toast("Message updated".to_string(), false));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Edit failed: {err}"), true));
            }
        }
    });
}

fn spawn_delete_message(
    client: AltingClient,
    message_id: MessageId,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client.delete_message(&message_id).await {
            Ok(()) => {
                let _ = tx.send(BackendMsg::MessageDeleted(message_id.to_string()));
                let _ = tx.send(BackendMsg::Toast("Message deleted".to_string(), false));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Delete failed: {err}"), true));
            }
        }
    });
}

fn spawn_toggle_reaction(
    client: AltingClient,
    message_id: MessageId,
    emoji: String,
    add: bool,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        let res = if add {
            client.add_reaction(&message_id, &emoji).await
        } else {
            client.remove_reaction(&message_id, &emoji).await
        };
        match res {
            Ok(msg) => {
                let _ = tx.send(BackendMsg::MessageUpserted(msg));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Reaction failed: {err}"), true));
            }
        }
    });
}

fn spawn_toggle_pin(
    client: AltingClient,
    message_id: MessageId,
    pin: bool,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        let res = if pin {
            client.pin_message(&message_id).await
        } else {
            client.unpin_message(&message_id).await
        };
        match res {
            Ok(()) => {
                let label = if pin {
                    "Pinned message"
                } else {
                    "Unpinned message"
                };
                let _ = tx.send(BackendMsg::Toast(label.to_string(), false));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Pin failed: {err}"), true));
            }
        }
    });
}

fn spawn_open_dm(
    client: AltingClient,
    target_principal: String,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client.open_dm(&target_principal).await {
            Ok(ch) => {
                let _ = tx.send(BackendMsg::ChannelOpened(ch));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("DM failed: {err}"), true));
            }
        }
    });
}

fn spawn_create_channel(
    client: AltingClient,
    name: String,
    is_private: bool,
    topic: String,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        let kind = if is_private {
            ChannelKind::Private
        } else {
            ChannelKind::Public
        };
        match client
            .create_channel(&CreateChannelRequest {
                name,
                kind,
                topic: if topic.is_empty() { None } else { Some(topic) },
                description: None,
            })
            .await
        {
            Ok(ch) => {
                let _ = tx.send(BackendMsg::ChannelOpened(ch));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Create failed: {err}"), true));
            }
        }
    });
}

fn open_invite(
    state: &mut AppState,
    client: &AltingClient,
    tx: &mpsc::UnboundedSender<BackendMsg>,
) {
    state.modal = Some(Modal::Invite(InviteModal::Working));
    spawn_create_invite(client.clone(), tx.clone());
}

fn spawn_create_agent(
    client: AltingClient,
    submission: BotCreateSubmission,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client.create_agent(&submission.request).await {
            Ok(created) => {
                let handle = created.agent.principal.handle.clone();
                let token = created.token;
                let webhook_error = if let Some(update) = submission.webhook_update() {
                    match client.update_agent(&handle, &update).await {
                        Ok(_) => None,
                        Err(err) => Some(err.to_string()),
                    }
                } else {
                    None
                };
                let _ = tx.send(BackendMsg::AgentCreated {
                    handle,
                    token,
                    webhook_error,
                });
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(err.to_string(), true));
            }
        }
    });
}

fn spawn_add_existing_bot(
    client: AltingClient,
    add: AddExistingBot,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client
            .invite_member(&add.channel_ref, &add.principal_id)
            .await
        {
            Ok(()) => {
                let _ = tx.send(BackendMsg::AgentAdded);
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(err.to_string(), true));
            }
        }
    });
}

fn spawn_create_invite(client: AltingClient, tx: mpsc::UnboundedSender<BackendMsg>) {
    tokio::spawn(async move {
        match client
            .create_invite(&CreateInviteRequest {
                max_uses: None,
                expires_in_hours: None,
            })
            .await
        {
            Ok(created) => {
                let _ = tx.send(BackendMsg::InviteCode(created.invite.code));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(err.to_string(), true));
            }
        }
    });
}

fn spawn_search(client: AltingClient, query: String, tx: mpsc::UnboundedSender<BackendMsg>) {
    tokio::spawn(async move {
        if let Ok(res) = client
            .search_messages(&SearchQuery {
                q: query.clone(),
                channel_id: None,
                limit: Some(15),
            })
            .await
        {
            let _ = tx.send(BackendMsg::SearchResults {
                query,
                hits: res.hits,
            });
        }
    });
}

fn spawn_resolve_prompt(
    client: AltingClient,
    prompt_id: alting_protocol::PromptId,
    selected_options: Vec<String>,
    comment: Option<String>,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client
            .resolve_prompt(
                &prompt_id,
                &ResolvePromptRequest {
                    selected_options,
                    comment,
                },
            )
            .await
        {
            Ok(prompt) => {
                let _ = tx.send(BackendMsg::PromptResolved(prompt));
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Prompt failed: {err}"), true));
            }
        }
    });
}

fn opener_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    command
}

fn spawn_opener(program: &str, path: &std::path::Path) -> std::io::Result<()> {
    let mut child = opener_command(program).arg(path).spawn()?;
    let _ = std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn spawn_open_attachment(
    client: AltingClient,
    attachment_id: String,
    filename: String,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        match client.download_attachment(&attachment_id).await {
            Ok(bytes) => {
                let dir = std::env::temp_dir().join("alting-tui");
                let _ = std::fs::create_dir_all(&dir);
                let safe_name = std::path::Path::new(&filename)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("attachment");
                let path = dir.join(format!("{attachment_id}-{safe_name}"));
                if let Err(err) = std::fs::write(&path, bytes) {
                    let _ = tx.send(BackendMsg::Toast(format!("Write failed: {err}"), true));
                    return;
                }
                #[cfg(target_os = "macos")]
                let opener = "open";
                #[cfg(not(target_os = "macos"))]
                let opener = "xdg-open";
                match spawn_opener(opener, &path) {
                    Ok(()) => {
                        let _ = tx.send(BackendMsg::OpenerStarted);
                        let _ = tx.send(BackendMsg::Toast(format!("Opened {safe_name}"), false));
                    }
                    Err(err) => {
                        let _ = tx.send(BackendMsg::Toast(format!("Open failed: {err}"), true));
                    }
                }
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::Toast(format!("Download failed: {err}"), true));
            }
        }
    });
}

fn format_client_error(err: &alting_core::ClientError) -> String {
    use std::error::Error as _;
    let mut deepest: Option<String> = None;
    let mut cur = err.source();
    while let Some(src) = cur {
        deepest = Some(src.to_string());
        cur = src.source();
    }
    match (err, deepest) {
        (alting_core::ClientError::Api { message, .. }, _) => message.clone(),
        (_, Some(root)) if !root.is_empty() => format!("{err} ({root})"),
        _ => err.to_string(),
    }
}

fn spawn_login(
    url: String,
    username: String,
    password: String,
    cfg_path: PathBuf,
    mut cfg: CliConfig,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        let client = match AltingClient::new(&url, None) {
            Ok(c) => c,
            Err(err) => {
                let _ = tx.send(BackendMsg::LoginFailed(format_client_error(&err)));
                return;
            }
        };
        match client
            .login(&LoginRequest {
                username,
                password,
                token_name: Some("alting-tui".to_string()),
            })
            .await
        {
            Ok(res) => {
                cfg.url = Some(url.clone());
                cfg.username = Some(res.principal.handle.clone());
                cfg.token = Some(res.token.clone());
                let _ = save_config(&cfg_path, &cfg);
                let authed = client.with_token(res.token);
                let _ = tx.send(BackendMsg::LoggedIn {
                    client: authed,
                    server_url: url,
                    me: res.principal,
                });
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::LoginFailed(format_client_error(&err)));
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_register(
    url: String,
    invite_code: String,
    username: String,
    display_name: Option<String>,
    password: String,
    cfg_path: PathBuf,
    mut cfg: CliConfig,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        let client = match AltingClient::new(&url, None) {
            Ok(c) => c,
            Err(err) => {
                let _ = tx.send(BackendMsg::LoginFailed(format_client_error(&err)));
                return;
            }
        };
        match client
            .register(&RegisterRequest {
                invite_code,
                username,
                password,
                display_name,
                email: None,
            })
            .await
        {
            Ok(res) => {
                cfg.url = Some(url.clone());
                cfg.username = Some(res.principal.handle.clone());
                cfg.token = Some(res.token.clone());
                let _ = save_config(&cfg_path, &cfg);
                let authed = client.with_token(res.token);
                let _ = tx.send(BackendMsg::LoggedIn {
                    client: authed,
                    server_url: url,
                    me: res.principal,
                });
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::LoginFailed(format_client_error(&err)));
            }
        }
    });
}

fn spawn_claim_probe(url: String, tx: mpsc::UnboundedSender<BackendMsg>) {
    let url = url.trim().to_string();
    if url.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let Ok(client) = AltingClient::new(&url, None) else {
            return;
        };
        let Ok(health) = client.health().await else {
            return;
        };
        let Some(bootstrapped) = health.get("bootstrapped").and_then(|v| v.as_bool()) else {
            return;
        };
        let _ = tx.send(BackendMsg::ClaimStatus { url, bootstrapped });
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_create_owner(
    url: String,
    username: String,
    display_name: Option<String>,
    password: String,
    cfg_path: PathBuf,
    mut cfg: CliConfig,
    tx: mpsc::UnboundedSender<BackendMsg>,
) {
    tokio::spawn(async move {
        let client = match AltingClient::new(&url, None) {
            Ok(c) => c,
            Err(err) => {
                let _ = tx.send(BackendMsg::LoginFailed(format_client_error(&err)));
                return;
            }
        };
        match client
            .bootstrap_owner(&BootstrapOwnerRequest {
                username,
                password,
                display_name,
                email: None,
            })
            .await
        {
            Ok(res) => {
                cfg.url = Some(url.clone());
                cfg.username = Some(res.principal.handle.clone());
                cfg.token = Some(res.token.clone());
                let _ = save_config(&cfg_path, &cfg);
                let authed = client.with_token(res.token);
                let _ = tx.send(BackendMsg::LoggedIn {
                    client: authed,
                    server_url: url,
                    me: res.principal,
                });
            }
            Err(err) => {
                let _ = tx.send(BackendMsg::LoginFailed(format_client_error(&err)));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use alting_protocol::{
        AgentInvokePolicy, AgentReadScope, ChecklistItem, ChecklistStatus, MessageBlock,
        PrincipalKind, ReactionGroup,
    };
    use ratatui::backend::TestBackend;
    use unicode_width::UnicodeWidthStr;

    fn sample_state() -> AppState {
        let mut state = AppState::new("https://alting.example.com".to_string());
        let human = PrincipalView {
            id: PrincipalId::new_human(),
            kind: PrincipalKind::Human,
            handle: "alice".to_string(),
            display_name: "Alice".to_string(),
            avatar_url: None,
            bio: String::new(),
            owner_human_id: None,
            created_at: 1_796_500_000_000,
        };
        let bot = PrincipalView {
            id: PrincipalId::new_agent(),
            kind: PrincipalKind::Agent,
            handle: "agy".to_string(),
            display_name: "Orchestrator".to_string(),
            avatar_url: None,
            bio: String::new(),
            owner_human_id: Some(human.id.clone()),
            created_at: 1_796_500_000_000,
        };
        let general = ChannelView {
            id: ChannelId::new(),
            kind: ChannelKind::Public,
            name: Some("general".to_string()),
            topic: "Omarchy TUI testing".to_string(),
            description: String::new(),
            is_archived: false,
            is_member: true,
            created_by: human.id.clone(),
            created_at: 1_796_500_000_000,
            last_read_seq: 0,
            unread_count: 0,
        };

        state.me = Some(human.clone());
        state.connection = ConnectionState::Connected;
        state.selected_channel_id = Some(general.id.clone());
        state.channels = vec![general.clone()];
        state.agents = vec![AgentConfigView {
            principal: bot.clone(),
            owner_human_id: human.id.clone(),
            description: "Builder".to_string(),
            read_scope: AgentReadScope::AllPublic,
            invoke_policy: AgentInvokePolicy::Everyone,
            max_auto_turns: 4,
            is_active: true,
        }];
        state.principals = vec![human.clone(), bot.clone()];
        state.messages = vec![
            MessageView {
                id: MessageId::new(),
                channel_id: general.id.clone(),
                thread_root_id: None,
                author: human.clone(),
                client_nonce: None,
                body: "Hey @agy how is the **TUI** looking?".to_string(),
                blocks: vec![],
                reactions: vec![ReactionGroup {
                    emoji: "🚀".to_string(),
                    count: 1,
                    principal_ids: vec![human.id.clone()],
                }],
                reply_count: 2,
                last_reply_at: Some(1_796_500_060_000),
                edited_at: None,
                created_at: 1_796_500_010_000,
            },
            MessageView {
                id: MessageId::new(),
                channel_id: general.id,
                thread_root_id: None,
                author: bot,
                client_nonce: None,
                body: "Crisp and ready for `Omarchy`!".to_string(),
                blocks: vec![MessageBlock::TaskChecklist {
                    title: Some("Checklist".to_string()),
                    steps: vec![ChecklistItem {
                        id: "1".to_string(),
                        label: "Render cleanly in Ghostty".to_string(),
                        status: ChecklistStatus::Done,
                    }],
                }],
                reactions: vec![],
                reply_count: 0,
                last_reply_at: None,
                edited_at: None,
                created_at: 1_796_500_020_000,
            },
        ];
        state
    }

    fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn tui_renders_wide_and_auto_collapses_sidebar_on_narrow_tile() {
        let mut state = sample_state();
        let mut term = Terminal::new(TestBackend::new(110, 32)).unwrap();
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let wide = buffer_text(&term);
        assert!(wide.contains("Channels"));
        assert!(wide.contains("# general"));
        assert!(wide.contains("@agy"));
        assert!(wide.contains("Render cleanly in Ghostty"));
        assert!(state.sidebar_visible && !state.is_compact);

        let mut narrow_term = Terminal::new(TestBackend::new(66, 24)).unwrap();
        narrow_term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let narrow = buffer_text(&narrow_term);
        assert!(state.is_compact && !state.sidebar_visible);
        assert!(narrow.contains("[☰] # general"));

        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        assert!(!state.is_compact && state.sidebar_visible);
    }

    fn envelope(
        event_type: &str,
        actor: &PrincipalId,
        payload: serde_json::Value,
    ) -> EventEnvelope {
        EventEnvelope {
            seq: 10,
            event_type: event_type.to_string(),
            channel_id: None,
            thread_root_id: None,
            actor_id: actor.clone(),
            payload,
            created_at: 1_796_500_100_000,
        }
    }

    #[test]
    fn welcome_resyncs_the_directory_without_acking_unapplied_events() {
        let follow = follow_up_welcome(4, 9);
        assert!(
            follow.resync_directory,
            "welcome must refetch channels and members"
        );
        assert_eq!(
            follow.last_seq, 4,
            "welcome head_seq is not applied yet, acking it skips the gap on the next reconnect"
        );
    }

    #[test]
    fn live_directory_events_update_the_sidebar() {
        let mut state = sample_state();
        let me = state.me.clone().unwrap();

        let bob = PrincipalView {
            id: PrincipalId::new_human(),
            kind: PrincipalKind::Human,
            handle: "bob".to_string(),
            display_name: "Bob".to_string(),
            avatar_url: None,
            bio: String::new(),
            owner_human_id: None,
            created_at: 1_796_500_100_000,
        };
        state.apply_event(envelope(
            "principal.created",
            &me.id,
            serde_json::to_value(&bob).unwrap(),
        ));

        let orbit_principal = PrincipalView {
            id: PrincipalId::new_agent(),
            kind: PrincipalKind::Agent,
            handle: "orbit".to_string(),
            display_name: "Orbit".to_string(),
            avatar_url: None,
            bio: "navigator".to_string(),
            owner_human_id: Some(me.id.clone()),
            created_at: 1_796_500_100_000,
        };
        let orbit = AgentConfigView {
            principal: orbit_principal,
            owner_human_id: me.id.clone(),
            description: "navigator".to_string(),
            read_scope: AgentReadScope::AllPublic,
            invoke_policy: AgentInvokePolicy::Everyone,
            max_auto_turns: 4,
            is_active: true,
        };
        let agent_event = envelope(
            "agent.created",
            &me.id,
            serde_json::to_value(&orbit).unwrap(),
        );
        state.apply_event(agent_event.clone());
        state.apply_event(agent_event);

        let ops = ChannelView {
            id: ChannelId::new(),
            kind: ChannelKind::Private,
            name: Some("ops".to_string()),
            topic: "Ops".to_string(),
            description: String::new(),
            is_archived: false,
            is_member: true,
            created_by: me.id.clone(),
            created_at: 1_796_500_100_000,
            last_read_seq: 0,
            unread_count: 0,
        };
        state.apply_event(EventEnvelope {
            seq: 11,
            event_type: "channel.member_joined".to_string(),
            channel_id: Some(ops.id.clone()),
            thread_root_id: None,
            actor_id: me.id.clone(),
            payload: serde_json::json!({
                "channel_id": ops.id,
                "principal_id": me.id,
                "channel": ops,
            }),
            created_at: 1_796_500_100_000,
        });

        let dm = ChannelView {
            id: ChannelId::new(),
            kind: ChannelKind::Dm,
            name: Some(format!("@{}", me.handle)),
            topic: String::new(),
            description: String::new(),
            is_archived: false,
            is_member: true,
            created_by: bob.id.clone(),
            created_at: 1_796_500_100_000,
            last_read_seq: 0,
            unread_count: 0,
        };
        state.apply_event(envelope(
            "channel.created",
            &bob.id,
            serde_json::to_value(&dm).unwrap(),
        ));

        let labels: Vec<String> = state
            .sidebar_entries()
            .into_iter()
            .map(|e| e.label())
            .collect();
        assert!(
            labels.iter().any(|label| label == "@bob"),
            "registered human missing from sidebar: {labels:?}"
        );
        assert_eq!(
            labels.iter().filter(|label| *label == "@orbit").count(),
            1,
            "new bot missing or duplicated: {labels:?}"
        );
        assert!(
            labels.iter().any(|label| label == "ops"),
            "invited channel missing from sidebar: {labels:?}"
        );
        assert!(
            !labels
                .iter()
                .any(|label| label == &format!("@{}", me.handle)),
            "DM named for the viewer must show the other person: {labels:?}"
        );
        let dm_entry = state
            .sidebar_entries()
            .into_iter()
            .find(|entry| entry.label() == "@bob" && entry.channel_id().is_some())
            .expect("DM with bob");
        assert_eq!(dm_entry.channel_id(), Some(&dm.id));
    }

    #[test]
    fn ctrl_u_updates_when_a_release_is_available_and_keeps_line_edits_otherwise() {
        assert_eq!(
            super::ctrl_u_action(KeySurface::Navigate, false),
            CtrlU::Update
        );
        assert_eq!(
            super::ctrl_u_action(KeySurface::Navigate, true),
            CtrlU::Update
        );
        assert_eq!(
            super::ctrl_u_action(KeySurface::Composer, false),
            CtrlU::KillLineToStart
        );
        assert_eq!(
            super::ctrl_u_action(KeySurface::Composer, true),
            CtrlU::Update
        );
        assert_eq!(
            super::ctrl_u_action(KeySurface::LoginField, false),
            CtrlU::ClearField
        );
        assert_eq!(
            super::ctrl_u_action(KeySurface::LoginField, true),
            CtrlU::Update
        );

        let ctrl_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        let ctrl_shift_u = KeyEvent::new(KeyCode::Char('U'), KeyModifiers::CONTROL);
        let plain_u = KeyEvent::new(KeyCode::Char('U'), KeyModifiers::NONE);
        assert!(super::is_ctrl_u(&ctrl_u));
        assert!(super::is_ctrl_u(&ctrl_shift_u));
        assert!(!super::is_ctrl_u(&plain_u));
    }

    #[test]
    fn composer_mention_detection_and_completion() {
        let mut state = sample_state();
        state.composer.set_text("hello @ag");
        let active = state.composer.active_mention().expect("active mention");
        assert_eq!(active.2, "ag");
        let candidates = state.mention_candidates(&active.2);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].handle, "agy");
        assert!(state.composer.apply_mention("agy"));
        assert_eq!(state.composer.text, "hello @agy ");
    }

    #[tokio::test]
    async fn composer_enter_with_alt_or_shift_inserts_newline_and_plain_enter_sends() {
        let mut state = sample_state();
        state.focus = FocusPane::Composer;
        let client = AltingClient::new("http://127.0.0.1:9", None).unwrap();
        let (tx, _rx) = mpsc::unbounded_channel::<BackendMsg>();
        state.composer.set_text("a");
        for (modifiers, expected) in [
            (KeyModifiers::ALT, "a\n"),
            (KeyModifiers::SHIFT, "a\n\n"),
            (KeyModifiers::NONE, ""),
        ] {
            handle_composer_key(
                KeyEvent::new(KeyCode::Enter, modifiers),
                &mut state,
                &client,
                &tx,
            );
            assert_eq!(state.composer.text, expected, "{modifiers:?}");
        }
    }

    #[test]
    fn tui_renders_help_and_quick_switcher_modals() {
        let mut state = sample_state();
        state.modal = Some(Modal::Help);
        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let help = buffer_text(&term);
        assert!(help.contains("Alting TUI Shortcuts"));
        assert!(help.contains("ctrl+u / U"));
        assert!(help.contains("Add a bot"));
        assert!(help.contains("Invite a human"));
        assert!(help.contains("New line"));
        assert!(help.contains("Esc / ?"));

        state.modal = Some(Modal::QuickSwitcher(QuickSwitcherModal {
            query: "gen".to_string(),
            ..Default::default()
        }));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let qs_text = buffer_text(&term);
        assert!(qs_text.contains("Jump or Search"));
        assert!(qs_text.contains("# general"));
    }

    #[test]
    fn tui_renders_join_with_invite_modal_and_extracts_invite_link() {
        let mut state = sample_state();
        let mut form = LoginModal::new(
            "https://alting.example.com/join/INVITE_XYZ".to_string(),
            None,
        );
        assert!(form.apply_invite_link_if_present());
        assert_eq!(form.mode, AuthMode::Register);
        assert_eq!(form.url, "https://alting.example.com");
        assert_eq!(form.invite_code, "INVITE_XYZ");
        assert_eq!(form.active_field, LoginField::Username);
        form.error = Some("HTTP error: connection timed out".to_string());
        state.modal = Some(Modal::Login(form));

        let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let text = buffer_text(&term);
        assert!(text.contains("Join Alting with Invite"));
        assert!(text.contains("INVITE_XYZ"));
        assert!(text.contains("connection timed out"));
        assert!(text.contains("Enter join"));
    }

    #[test]
    fn footer_shows_update_hint_only_when_a_newer_release_is_known() {
        let mut state = sample_state();
        let mut term = Terminal::new(TestBackend::new(110, 32)).unwrap();
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let current = buffer_text(&term);
        assert!(!current.contains("ctrl+u: update"));
        assert!(current.contains("Alt+Enter newline"));

        state.available_update = Some("v0.1.9".to_string());
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let with_update = buffer_text(&term);
        assert!(with_update.contains("Enter send"));
        assert!(with_update.contains("ctrl+u: update v0.1.9"));

        state.set_toast("Signed in", false);
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let toast = buffer_text(&term);
        assert!(toast.contains("Signed in"));
        assert!(!toast.contains("ctrl+u: update"));
    }

    #[test]
    fn update_footer_keeps_the_notice_and_truncates_hints_first() {
        let hints = " INSERT  ·  Enter send  ·  Esc navigate  ·  Ctrl+K jump";
        let wide = ui::layout_update_footer(hints, "v0.1.9", 100);
        assert_eq!(wide.hints, hints);
        assert_eq!(wide.notice, "ctrl+u: update v0.1.9");
        assert_eq!(
            wide.hints.width() + wide.gap.width() + wide.notice.width(),
            100
        );

        let medium = ui::layout_update_footer(hints, "v0.1.9", 40);
        assert!(medium.hints.starts_with(" I"));
        assert!(medium.hints.width() < hints.width());
        assert_eq!(medium.notice, "ctrl+u: update v0.1.9");
        assert_eq!(
            medium.hints.width() + medium.gap.width() + medium.notice.width(),
            40
        );

        let narrow = ui::layout_update_footer(hints, "v0.1.9", 20);
        assert_eq!(narrow.notice, "U: update v0.1.9");
        assert!(narrow.hints.width() < hints.width());
        assert_eq!(
            narrow.hints.width() + narrow.gap.width() + narrow.notice.width(),
            20
        );

        let tight = ui::layout_update_footer(hints, "v0.1.9", 8);
        assert_eq!(tight.hints, "");
        assert_eq!(tight.notice, "U: upda…");
        assert_eq!(tight.notice.width(), 8);
    }

    #[test]
    fn tui_shows_bot_token_and_invite_link_until_dismissed() {
        let mut state = sample_state();
        state.modal = Some(Modal::AddBot(AddBotModal::show_token(
            "deploy".to_string(),
            "bot-token-once".to_string(),
            Some(
                "server returned 403 (forbidden): only the bot's owner can update its configuration"
                    .to_string(),
            ),
        )));
        let mut term = Terminal::new(TestBackend::new(100, 32)).unwrap();
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let text = buffer_text(&term);
        assert!(text.contains("bot-token-once"));
        assert!(text.contains("Copy this now, it won't be shown again."));
        assert!(text.contains("Webhook was not saved"));
        assert!(text.contains("bot's owner"));

        let form = AddBotForm {
            error: Some(
                "server returned 403 (forbidden): only human accounts can create bots".to_string(),
            ),
            ..AddBotForm::default()
        };
        state.modal = Some(Modal::AddBot(AddBotModal::Form(form)));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let form_text = buffer_text(&term);
        assert!(form_text.contains("only human"));
        assert!(form_text.contains("create bots"));

        state.modal = Some(Modal::Invite(InviteModal::from_code(
            "https://alting.example.com",
            "alt_inv_xyz",
        )));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let invite = buffer_text(&term);
        assert!(invite.contains("https://alting.example.com/join/alt_inv_xyz"));
        assert!(invite.contains("Copy this now, it won't be shown again."));
        assert!(invite.contains("c copy"));

        state.modal = Some(Modal::Invite(InviteModal::fail(
            "server returned 403 (forbidden): only human accounts can create workspace invites",
        )));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let failed = buffer_text(&term);
        assert!(failed.contains("workspace invites"));
    }

    #[test]
    fn create_owner_requires_matching_passwords() {
        let mut form = LoginModal::new("http://127.0.0.1:8080".into(), Some("dev".into()));
        form.set_mode(AuthMode::CreateOwner);
        form.password = "secret".into();
        form.confirm_password = "other".into();
        assert_eq!(form.submit_block(), Some("Passwords do not match."));
        form.confirm_password = "secret".into();
        assert_eq!(form.submit_block(), None);
        assert!(form.fields().contains(&LoginField::ConfirmPassword));
    }

    #[test]
    fn unclaimed_sign_in_failure_names_the_missing_owner() {
        let mut form = LoginModal::new("http://127.0.0.1:8080".into(), None);
        form.server_bootstrapped = Some(false);
        assert_eq!(
            form.sign_in_failure_message("invalid username or password"),
            "This server has no owner yet."
        );
        form.server_bootstrapped = Some(true);
        assert_eq!(
            form.sign_in_failure_message("invalid username or password"),
            "invalid username or password"
        );
        form.mode = AuthMode::CreateOwner;
        form.server_bootstrapped = Some(false);
        assert_eq!(
            form.sign_in_failure_message("workspace already bootstrapped"),
            "workspace already bootstrapped"
        );
    }

    #[test]
    fn tui_renders_create_owner_and_unclaimed_sign_in() {
        let mut state = sample_state();
        let mut form = LoginModal::new("http://127.0.0.1:8080".into(), Some("dev".into()));
        form.server_bootstrapped = Some(false);
        state.modal = Some(Modal::Login(form.clone()));
        let mut term = Terminal::new(TestBackend::new(100, 32)).unwrap();
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let sign_in = buffer_text(&term);
        assert!(sign_in.contains("Create owner"));
        assert!(sign_in.contains("This server has no owner yet."));

        form.set_mode(AuthMode::CreateOwner);
        form.password = "secret".into();
        form.confirm_password = "secret".into();
        state.modal = Some(Modal::Login(form));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let create = buffer_text(&term);
        assert!(create.contains("Create owner"));
        assert!(create.contains("••••••"));
        assert!(create.contains("Enter create owner"));
    }

    #[test]
    fn empty_channel_and_sign_in_show_the_logo_until_the_terminal_is_small() {
        let mut state = sample_state();
        state.messages.clear();
        let mut term = Terminal::new(TestBackend::new(100, 32)).unwrap();
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let empty = buffer_text(&term);
        assert!(empty.contains("██     ▀"));
        assert!(empty.contains("No messages yet"));

        let mut normal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        normal.draw(|f| ui::draw(f, &mut state)).unwrap();
        let fitted = buffer_text(&normal);
        assert!(fitted.contains("██     ▀"));
        assert!(fitted.contains("No messages yet"));

        let mut short = Terminal::new(TestBackend::new(100, 19)).unwrap();
        short.draw(|f| ui::draw(f, &mut state)).unwrap();
        let hidden = buffer_text(&short);
        assert!(!hidden.contains("██     ▀"));
        assert!(hidden.contains("No messages yet"));

        state.modal = Some(Modal::Login(LoginModal::new(
            "http://127.0.0.1:8080".into(),
            None,
        )));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let sign_in = buffer_text(&term);
        assert!(sign_in.contains("Sign in to Alting"));
        assert!(sign_in.contains("██     ▀"));
    }

    #[test]
    fn update_modal_shows_the_installer_step_then_the_failure() {
        let mut state = sample_state();
        let mut session =
            crate::self_update::UpdateSession::start(std::path::PathBuf::from("/tmp/alting"));
        session.push_line("==> Building alting CLI + TUI in release mode...".into());
        state.update = Some(session);
        state.modal = Some(Modal::Update);
        let mut term = Terminal::new(TestBackend::new(100, 32)).unwrap();
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let running = buffer_text(&term);
        assert!(running.contains("Building alting CLI"));
        assert!(running.contains('█'));
        assert!(running.contains('░'));

        state
            .update
            .as_mut()
            .unwrap()
            .push_line("error: cargo failed".into());
        state
            .update
            .as_mut()
            .unwrap()
            .finish(false, "update failed with status exit status: 1".into());
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let failed = buffer_text(&term);
        assert!(failed.contains("update failed with status exit status: 1"));
        assert!(failed.contains("error: cargo failed"));
        assert!(failed.contains("Esc close"));

        let mut session =
            crate::self_update::UpdateSession::start(std::path::PathBuf::from("/tmp/alting"));
        session.push_line("==> Done! Installed: alting 0.1.11".into());
        session.finish(true, String::new());
        state.update = Some(session);
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        assert!(buffer_text(&term).contains("updated to v0.1.11, reloading..."));
    }

    fn open_thread_composer(state: &mut AppState) {
        state.inspector = Some(InspectorKind::Thread);
        state.active_thread_root = state.messages.first().cloned();
        state.focus = FocusPane::InspectorComposer;
    }

    #[test]
    fn composer_shows_text_past_the_first_line_and_scrolls_to_the_cursor() {
        let mut state = sample_state();
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();

        open_thread_composer(&mut state);
        state
            .thread_composer
            .set_text(format!("wrapstart {} WRAP_END", "x".repeat(80)));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let wrapped = buffer_text(&term);
        assert!(
            wrapped.contains("WRAP_END"),
            "thread composer clipped the wrapped tail:\n{wrapped}"
        );

        let mut lines = vec!["THREAD_TOP".to_string()];
        for i in 1..11 {
            lines.push(format!("thread-mid-{i:02}"));
        }
        lines.push("THREAD_END".to_string());
        state.thread_composer.set_text(lines.join("\n"));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let scrolled = buffer_text(&term);
        assert!(
            scrolled.contains("THREAD_END"),
            "thread composer hid the cursor line:\n{scrolled}"
        );
        assert!(
            !scrolled.contains("THREAD_TOP"),
            "thread composer stayed pinned to the first lines:\n{scrolled}"
        );

        state.focus = FocusPane::Composer;
        state
            .composer
            .set_text(format!("mainstart {} MAIN_END", "y".repeat(80)));
        term.draw(|f| ui::draw(f, &mut state)).unwrap();
        let main_wrapped = buffer_text(&term);
        assert!(
            main_wrapped.contains("MAIN_END"),
            "channel composer clipped the wrapped tail:\n{main_wrapped}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn opener_child_has_null_stdio_and_its_own_session() {
        let report = std::env::temp_dir().join(format!(
            "alting-opener-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let script = concat!(
            "fd0=$(readlink /proc/$$/fd/0); ",
            "fd1=$(readlink /proc/$$/fd/1); ",
            "fd2=$(readlink /proc/$$/fd/2); ",
            "printf '%s\\n%s\\n%s\\n' \"$fd0\" \"$fd1\" \"$fd2\" > \"$1\"; ",
            "exec sleep 30",
        );
        let child = opener_command("sh")
            .arg("-c")
            .arg(script)
            .arg("sh")
            .arg(&report)
            .spawn()
            .unwrap();
        let child = KillChild(child);
        let body = wait_for_report(&report);
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", child.0.id())).unwrap();
        let (session, tty) = linux_session_and_tty(&stat);
        let parent_session = unsafe { libc::getsid(0) };
        drop(child);
        let _ = std::fs::remove_file(&report);
        let lines: Vec<_> = body.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        assert_eq!(
            lines,
            ["/dev/null", "/dev/null", "/dev/null"],
            "opener stdio must be /dev/null, got {body:?}"
        );
        assert_ne!(
            session, parent_session,
            "opener must leave the TUI session (child {session}, parent {parent_session})"
        );
        assert_eq!(tty, 0, "opener must have no controlling terminal");
    }

    #[cfg(target_os = "linux")]
    fn wait_for_report(path: &std::path::Path) -> String {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            if let Ok(text) = std::fs::read_to_string(path) {
                if text.lines().count() >= 3 {
                    return text;
                }
            }
            if std::time::Instant::now() > deadline {
                panic!("opener did not write {}", path.display());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_session_and_tty(stat: &str) -> (i32, i32) {
        let rest = stat.rsplit_once(')').unwrap().1;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        (fields[3].parse().unwrap(), fields[4].parse().unwrap())
    }

    #[cfg(target_os = "linux")]
    struct KillChild(std::process::Child);

    #[cfg(target_os = "linux")]
    impl Drop for KillChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
