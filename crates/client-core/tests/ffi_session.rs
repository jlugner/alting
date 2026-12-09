use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alting_core::ffi::{
    FfiAgentInvokePolicy, FfiAgentReadScope, FfiChannel, FfiChannelKind, FfiClientEngine,
    FfiConnectionStatus, FfiMessage, FfiMessageBlock, FfiPromptResolution, FfiSessionListener,
    FfiUpdateAgentRequest, WsTimings,
};
use alting_core::AltingClient;
use alting_protocol::SendMessageRequest;
use alting_server::db::init_db;
use alting_server::{build_router, AppState};
use tempfile::TempDir;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Notify};

async fn spawn_test_server() -> (String, TempDir) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("server.db");
    let pool = init_db(db_path.to_str().unwrap()).await.unwrap();
    let app = build_router(AppState::new(pool));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

#[derive(Default)]
struct RecordedEvents {
    statuses: Vec<FfiConnectionStatus>,
    resync_directory: u32,
    upserted_messages: Vec<FfiMessage>,
    deleted_messages: Vec<(String, String)>,
    channels: Vec<FfiChannel>,
}

struct TestListener {
    events: Mutex<RecordedEvents>,
    notify: Notify,
}

impl TestListener {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            events: Mutex::new(RecordedEvents::default()),
            notify: Notify::new(),
        })
    }

    async fn wait_for<F>(&self, mut pred: F)
    where
        F: FnMut(&RecordedEvents) -> bool,
    {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            {
                let guard = self.events.lock().unwrap();
                if pred(&guard) {
                    return;
                }
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for FFI listener event");
            let _ = tokio::time::timeout(remaining, self.notify.notified()).await;
        }
    }
}

impl FfiSessionListener for TestListener {
    fn on_connection_status(&self, status: FfiConnectionStatus) {
        self.events.lock().unwrap().statuses.push(status);
        self.notify.notify_waiters();
    }

    fn on_resync_directory(&self) {
        self.events.lock().unwrap().resync_directory += 1;
        self.notify.notify_waiters();
    }

    fn on_message_upserted(&self, message: FfiMessage) {
        self.events.lock().unwrap().upserted_messages.push(message);
        self.notify.notify_waiters();
    }

    fn on_message_deleted(&self, channel_id: String, message_id: String) {
        self.events
            .lock()
            .unwrap()
            .deleted_messages
            .push((channel_id, message_id));
        self.notify.notify_waiters();
    }

    fn on_channel_created_or_updated(&self, channel: FfiChannel) {
        self.events.lock().unwrap().channels.push(channel);
        self.notify.notify_waiters();
    }

    fn on_activity(
        &self,
        _principal_id: String,
        _channel_id: String,
        _thread_root_id: Option<String>,
        _status: Option<String>,
    ) {
        self.notify.notify_waiters();
    }

    fn on_prompt_resolved(
        &self,
        _prompt_id: String,
        _channel_id: String,
        _message_id: String,
        _resolution: FfiPromptResolution,
    ) {
        self.notify.notify_waiters();
    }
}

#[tokio::test]
async fn ffi_bootstrap_connect_and_receive_message_upserted() {
    let (base_url, _server_dir) = spawn_test_server().await;
    let client_dir = TempDir::new().unwrap();
    let engine = FfiClientEngine::new(client_dir.path().to_str().unwrap().to_string()).unwrap();

    let auth = engine
        .bootstrap_owner(
            base_url.clone(),
            "jesper".to_string(),
            "correct-horse-battery".to_string(),
            Some("Jesper".to_string()),
            None,
        )
        .await
        .unwrap();
    assert_eq!(auth.principal.handle, "jesper");
    assert!(auth.token.starts_with("alt_tok_"));

    let listener = TestListener::new();
    let session = engine
        .connect_session(base_url.clone(), auth.token.clone(), listener.clone())
        .await
        .unwrap();

    listener
        .wait_for(|e| {
            e.statuses.contains(&FfiConnectionStatus::Connected) && e.resync_directory >= 1
        })
        .await;

    let me = session.me().await.unwrap();
    assert_eq!(me.handle, "jesper");

    let channels = session.list_channels().await.unwrap();
    assert!(channels.iter().any(|c| c.name.as_deref() == Some("general")));

    let created_ch = session
        .create_channel(
            "engineering".to_string(),
            FfiChannelKind::Public,
            Some("Eng updates".to_string()),
            None,
        )
        .await
        .unwrap();
    assert_eq!(created_ch.name.as_deref(), Some("engineering"));

    listener
        .wait_for(|e| {
            e.channels
                .iter()
                .any(|c| c.name.as_deref() == Some("engineering"))
        })
        .await;

    let sent = session
        .send_message(
            "general".to_string(),
            "Hello from UniFFI!".to_string(),
            None,
            Some("nonce-1".to_string()),
            vec![],
        )
        .await
        .unwrap();
    assert_eq!(sent.body, "Hello from UniFFI!");

    listener
        .wait_for(|e| e.upserted_messages.iter().any(|m| m.id == sent.id))
        .await;

    let reply = session
        .send_message(
            "general".to_string(),
            "Thread reply".to_string(),
            Some(sent.id.clone()),
            None,
            vec![],
        )
        .await
        .unwrap();

    let thread = session.get_thread(sent.id.clone(), None).await.unwrap();
    assert_eq!(thread.root_message.id, sent.id);
    assert_eq!(thread.replies.len(), 1);
    assert_eq!(thread.replies[0].id, reply.id);

    session.pin_message(sent.id.clone()).await.unwrap();
    let pins = session.list_pins("general".to_string()).await.unwrap();
    assert!(pins.iter().any(|p| p.id == sent.id));
    session.unpin_message(sent.id.clone()).await.unwrap();

    session
        .add_reaction(sent.id.clone(), "rocket".to_string())
        .await
        .unwrap();
    listener
        .wait_for(|e| {
            e.upserted_messages.iter().any(|m| {
                m.id == sent.id && m.reactions.iter().any(|r| r.emoji == "rocket" && r.count == 1)
            })
        })
        .await;
    session
        .remove_reaction(sent.id.clone(), "rocket".to_string())
        .await
        .unwrap();
    listener
        .wait_for(|e| {
            e.upserted_messages
                .iter()
                .rev()
                .find(|m| m.id == sent.id)
                .is_some_and(|m| m.reactions.is_empty())
        })
        .await;

    let hits = session
        .search_messages("UniFFI".to_string(), None, None)
        .await
        .unwrap();
    assert!(hits.iter().any(|h| h.message.id == sent.id));

    let agent = session
        .create_agent(
            "builder".to_string(),
            Some("Builder".to_string()),
            Some("Builds things".to_string()),
            FfiAgentReadScope::AllPublic,
            FfiAgentInvokePolicy::Everyone,
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(agent.agent.principal.handle, "builder");
    let agents = session.list_agents().await.unwrap();
    assert_eq!(agents.len(), 1);

    let updated_agent = session
        .update_agent(
            "builder".to_string(),
            Some("Updated description".to_string()),
            None,
            None,
            None,
            Some(5),
            Some(true),
        )
        .await
        .unwrap();
    assert_eq!(updated_agent.description, "Updated description");
    assert_eq!(updated_agent.max_auto_turns, 5);

    let invite_code = session.create_invite(Some(2), Some(24)).await.unwrap();
    let reg = engine
        .register(
            base_url.clone(),
            invite_code,
            "alice".to_string(),
            "alice-pass-123".to_string(),
            Some("Alice".to_string()),
            None,
        )
        .await
        .unwrap();
    assert_eq!(reg.principal.handle, "alice");

    let logged_in = engine
        .login(
            base_url,
            "alice".to_string(),
            "alice-pass-123".to_string(),
            Some("mac-app".to_string()),
        )
        .await
        .unwrap();
    assert_eq!(logged_in.principal.handle, "alice");

    let principals = session.list_principals().await.unwrap();
    assert!(principals.iter().any(|p| p.handle == "jesper"));
    assert!(principals.iter().any(|p| p.handle == "alice"));
    assert!(principals.iter().any(|p| p.handle == "builder"));

    let dm = session.open_dm("@alice".to_string()).await.unwrap();
    assert_eq!(dm.kind, FfiChannelKind::Dm);
    assert_eq!(dm.name.as_deref(), Some("@alice"));

    let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDRffi-png".to_vec();
    let avatar = session
        .upload_attachment(
            "me.png".to_string(),
            "image/png".to_string(),
            png_bytes.clone(),
            None,
            "avatar".to_string(),
        )
        .await
        .unwrap();
    assert_eq!(avatar.mime_type, "image/png");
    let fetched_avatar = session.download_attachment(avatar.id.clone()).await.unwrap();
    assert_eq!(fetched_avatar, png_bytes);

    let updated_me = session
        .update_my_profile(
            Some("Jesper L".to_string()),
            Some("Founder".to_string()),
            Some(avatar.url.clone()),
            false,
        )
        .await
        .unwrap();
    assert_eq!(updated_me.display_name, "Jesper L");
    assert_eq!(updated_me.avatar_url.as_deref(), Some(avatar.url.as_str()));

    let updated_bot_avatar = session
        .update_agent_config(
            "builder".to_string(),
            FfiUpdateAgentRequest {
                avatar_url: Some(avatar.url.clone()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        updated_bot_avatar.principal.avatar_url.as_deref(),
        Some(avatar.url.as_str())
    );

    let cleared_bot_avatar = session
        .update_agent_config(
            "builder".to_string(),
            FfiUpdateAgentRequest {
                clear_avatar: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(cleared_bot_avatar.principal.avatar_url.is_none());

    let channel_att = session
        .upload_attachment(
            "chart.png".to_string(),
            "image/png".to_string(),
            png_bytes.clone(),
            Some("general".to_string()),
            "channel".to_string(),
        )
        .await
        .unwrap();
    let att_msg = session
        .send_message_with_blocks(
            "general".to_string(),
            "".to_string(),
            None,
            vec![FfiMessageBlock::AttachmentRef {
                attachment_id: channel_att.id.clone(),
                filename: channel_att.filename.clone(),
                mime_type: channel_att.mime_type.clone(),
                size_bytes: channel_att.size_bytes,
            }],
            None,
        )
        .await
        .unwrap();
    assert_eq!(att_msg.body, "");
    assert_eq!(att_msg.blocks.len(), 1);

    session.disconnect();
    listener
        .wait_for(|e| e.statuses.contains(&FfiConnectionStatus::Disconnected))
        .await;
}

#[tokio::test]
async fn ffi_listener_receives_channel_the_member_was_invited_to() {
    let (base_url, _server_dir) = spawn_test_server().await;
    let owner_dir = TempDir::new().unwrap();
    let engine = FfiClientEngine::new(owner_dir.path().to_str().unwrap().to_string()).unwrap();
    let auth = engine
        .bootstrap_owner(
            base_url.clone(),
            "dev".to_string(),
            "password123".to_string(),
            Some("Dev".to_string()),
            None,
        )
        .await
        .unwrap();
    let owner_listener = TestListener::new();
    let owner = engine
        .connect_session(base_url.clone(), auth.token, owner_listener.clone())
        .await
        .unwrap();
    owner_listener
        .wait_for(|events| events.statuses.contains(&FfiConnectionStatus::Connected))
        .await;

    let invite = owner.create_invite(Some(2), Some(24)).await.unwrap();
    let alice_auth = engine
        .register(
            base_url.clone(),
            invite,
            "alice".to_string(),
            "password123".to_string(),
            Some("Alice".to_string()),
            None,
        )
        .await
        .unwrap();
    let alice_dir = TempDir::new().unwrap();
    let alice_engine = FfiClientEngine::new(alice_dir.path().to_str().unwrap().to_string()).unwrap();
    let alice_listener = TestListener::new();
    let _alice = alice_engine
        .connect_session(base_url, alice_auth.token, alice_listener.clone())
        .await
        .unwrap();
    alice_listener
        .wait_for(|events| events.statuses.contains(&FfiConnectionStatus::Connected))
        .await;

    let ops = owner
        .create_channel(
            "ops".to_string(),
            FfiChannelKind::Private,
            Some("Ops".to_string()),
            None,
        )
        .await
        .unwrap();
    owner
        .invite_member(ops.id, alice_auth.principal.id)
        .await
        .unwrap();

    alice_listener
        .wait_for(|events| {
            events
                .channels
                .iter()
                .any(|channel| channel.name.as_deref() == Some("ops") && channel.is_member)
        })
        .await;
}

struct BlackholeProxy {
    url: String,
    blackhole_tx: watch::Sender<u64>,
    accepted: Arc<AtomicUsize>,
}

impl BlackholeProxy {
    async fn spawn(upstream_url: &str) -> Self {
        let upstream: SocketAddr = upstream_url.trim_start_matches("http://").parse().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (blackhole_tx, blackhole_rx) = watch::channel(0u64);
        let accepted = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&accepted);
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                counter.fetch_add(1, Ordering::SeqCst);
                let mut blackhole = blackhole_rx.clone();
                blackhole.borrow_and_update();
                tokio::spawn(proxy_connection(client, upstream, blackhole));
            }
        });
        Self {
            url,
            blackhole_tx,
            accepted,
        }
    }

    fn blackhole_open_connections(&self) {
        self.blackhole_tx.send_modify(|generation| *generation += 1);
    }

    fn accepted(&self) -> usize {
        self.accepted.load(Ordering::SeqCst)
    }
}

async fn proxy_connection(
    mut client: TcpStream,
    upstream: SocketAddr,
    mut blackhole: watch::Receiver<u64>,
) {
    let Ok(mut server) = TcpStream::connect(upstream).await else {
        return;
    };
    tokio::select! {
        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => return,
        _ = blackhole.changed() => {}
    }
    drop(server);
    let mut buf = [0u8; 4096];
    while matches!(client.read(&mut buf).await, Ok(n) if n > 0) {}
}

fn fast_ws_timings() -> WsTimings {
    WsTimings {
        connect_timeout: Duration::from_secs(2),
        ping_interval: Duration::from_millis(200),
        idle_timeout: Duration::from_secs(1),
        send_timeout: Duration::from_millis(500),
        backoff_base: Duration::from_millis(50),
    }
}

fn statuses_since(listener: &TestListener, start: usize) -> Vec<FfiConnectionStatus> {
    listener.events.lock().unwrap().statuses[start..].to_vec()
}

fn reconnected(statuses: &[FfiConnectionStatus]) -> bool {
    statuses
        .iter()
        .position(|s| *s == FfiConnectionStatus::Reconnecting)
        .is_some_and(|i| statuses[i..].contains(&FfiConnectionStatus::Connected))
}

async fn bootstrap_dev(engine: &FfiClientEngine, base_url: &str) -> String {
    engine
        .bootstrap_owner(
            base_url.to_string(),
            "dev".to_string(),
            "password123".to_string(),
            Some("Dev".to_string()),
            None,
        )
        .await
        .unwrap()
        .token
}

#[tokio::test]
async fn ffi_ws_reconnects_after_half_open_socket_and_receives_missed_message() {
    let (base_url, _server_dir) = spawn_test_server().await;
    let proxy = BlackholeProxy::spawn(&base_url).await;
    let client_dir = TempDir::new().unwrap();
    let engine = FfiClientEngine::new(client_dir.path().to_str().unwrap().to_string()).unwrap();
    let token = bootstrap_dev(&engine, &base_url).await;

    let listener = TestListener::new();
    let _session = engine
        .connect_session_with_timings(
            proxy.url.clone(),
            token.clone(),
            listener.clone(),
            fast_ws_timings(),
        )
        .await
        .unwrap();
    listener
        .wait_for(|e| e.statuses.contains(&FfiConnectionStatus::Connected))
        .await;
    assert_eq!(proxy.accepted(), 1);

    let start = listener.events.lock().unwrap().statuses.len();
    proxy.blackhole_open_connections();

    let direct = AltingClient::new(&base_url, Some(token)).unwrap();
    let sent = direct
        .send_message(
            "general",
            &SendMessageRequest {
                body: "sent while the socket is half-open".to_string(),
                thread_root_id: None,
                client_nonce: None,
                blocks: vec![],
            },
        )
        .await
        .unwrap();
    let sent_id = sent.id.to_string();

    listener
        .wait_for(|e| e.upserted_messages.iter().any(|m| m.id == sent_id))
        .await;
    assert!(reconnected(&statuses_since(&listener, start)));
    assert!(proxy.accepted() >= 2);
}

#[tokio::test]
async fn ffi_ws_heartbeat_keeps_idle_connection_open() {
    let (base_url, _server_dir) = spawn_test_server().await;
    let client_dir = TempDir::new().unwrap();
    let engine = FfiClientEngine::new(client_dir.path().to_str().unwrap().to_string()).unwrap();
    let token = bootstrap_dev(&engine, &base_url).await;

    let listener = TestListener::new();
    let _session = engine
        .connect_session_with_timings(base_url, token, listener.clone(), fast_ws_timings())
        .await
        .unwrap();
    listener
        .wait_for(|e| e.statuses.contains(&FfiConnectionStatus::Connected))
        .await;
    let start = listener.events.lock().unwrap().statuses.len();

    tokio::time::sleep(fast_ws_timings().idle_timeout * 3).await;

    assert!(!statuses_since(&listener, start).contains(&FfiConnectionStatus::Reconnecting));
}

#[tokio::test]
async fn ffi_ws_reconnect_now_skips_backoff() {
    let (base_url, _server_dir) = spawn_test_server().await;
    let proxy = BlackholeProxy::spawn(&base_url).await;
    let client_dir = TempDir::new().unwrap();
    let engine = FfiClientEngine::new(client_dir.path().to_str().unwrap().to_string()).unwrap();
    let token = bootstrap_dev(&engine, &base_url).await;

    let timings = WsTimings {
        backoff_base: Duration::from_secs(60),
        ..WsTimings::default()
    };
    let listener = TestListener::new();
    let session = engine
        .connect_session_with_timings(proxy.url.clone(), token, listener.clone(), timings)
        .await
        .unwrap();
    listener
        .wait_for(|e| e.statuses.contains(&FfiConnectionStatus::Connected))
        .await;
    assert_eq!(proxy.accepted(), 1);

    let start = listener.events.lock().unwrap().statuses.len();
    session.reconnect_now();

    listener
        .wait_for(|e| reconnected(&e.statuses[start..]))
        .await;
    assert_eq!(proxy.accepted(), 2);
}
