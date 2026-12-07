use std::time::Duration;

use alting_core::{AltingClient, WsConnection};
use alting_protocol::{
    AgentConfigView, AgentInvokePolicy, AgentReadScope, BootstrapOwnerRequest, ChannelKind,
    CreateAgentRequest, CreateChannelRequest, CreateInviteRequest, EventEnvelope, PrincipalView,
    RegisterRequest, ServerFrame,
};
use alting_server::db::init_db;
use alting_server::{build_router, AppState};
use tempfile::TempDir;

async fn spawn_test_server() -> (String, TempDir) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let pool = init_db(db_path.to_str().unwrap()).await.unwrap();
    let app = build_router(AppState::new(pool));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

async fn catch_up(ws: &mut WsConnection) {
    loop {
        match ws.next_frame().await.unwrap().unwrap() {
            ServerFrame::Welcome { .. } | ServerFrame::Event { .. } => {}
            ServerFrame::CaughtUp { .. } => return,
            other => panic!("unexpected frame during catch-up: {other:?}"),
        }
    }
}

async fn next_event_where(
    ws: &mut WsConnection,
    timeout: Duration,
    mut pred: impl FnMut(&EventEnvelope) -> bool,
) -> Option<EventEnvelope> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match tokio::time::timeout(remaining, ws.next_frame()).await {
            Ok(Ok(Some(ServerFrame::Event { event }))) if pred(&event) => return Some(event),
            Ok(Ok(Some(_))) => {}
            _ => return None,
        }
    }
}

#[tokio::test]
async fn principal_and_membership_changes_reach_open_websockets() {
    let (base_url, _dir) = spawn_test_server().await;
    let anon = AltingClient::new(&base_url, None).unwrap();
    let boot = anon
        .bootstrap_owner(&BootstrapOwnerRequest {
            username: "dev".to_string(),
            password: "password123".to_string(),
            display_name: Some("Dev".to_string()),
            email: None,
        })
        .await
        .unwrap();
    let owner = anon.with_token(boot.token);
    let mut owner_ws = owner.connect_ws(0).await.unwrap();
    catch_up(&mut owner_ws).await;

    let created = owner
        .create_agent(&CreateAgentRequest {
            handle: "orbit".to_string(),
            display_name: Some("Orbit".to_string()),
            description: Some("navigator".to_string()),
            read_scope: AgentReadScope::AllPublic,
            invoke_policy: AgentInvokePolicy::Everyone,
            trusted_callers: None,
            scopes: None,
        })
        .await
        .unwrap();

    let principal_event = next_event_where(&mut owner_ws, Duration::from_millis(500), |event| {
        event.event_type == "principal.created"
            && event.payload["handle"] == "orbit"
    })
    .await
    .expect("creating a bot emits principal.created to connected clients");
    assert!(principal_event.channel_id.is_none());
    let principal: PrincipalView = serde_json::from_value(principal_event.payload).unwrap();
    assert_eq!(principal.id, created.agent.principal.id);
    assert_eq!(principal.kind, alting_protocol::PrincipalKind::Agent);

    let agent_event = next_event_where(&mut owner_ws, Duration::from_millis(500), |event| {
        event.event_type == "agent.created" && event.payload["principal"]["handle"] == "orbit"
    })
    .await
    .expect("creating a bot emits agent.created to connected clients");
    assert!(agent_event.channel_id.is_none());
    let agent: AgentConfigView = serde_json::from_value(agent_event.payload.clone()).unwrap();
    assert_eq!(agent.principal.id, created.agent.principal.id);
    assert_eq!(agent.description, "navigator");
    let raw = agent_event.payload.to_string();
    assert!(
        !raw.contains(&created.token),
        "bot token must stay off the websocket"
    );

    let invite = owner
        .create_invite(&CreateInviteRequest {
            max_uses: Some(2),
            expires_in_hours: Some(24),
        })
        .await
        .unwrap();
    let reg = anon
        .register(&RegisterRequest {
            invite_code: invite.invite.code,
            username: "alice".to_string(),
            password: "password123".to_string(),
            display_name: Some("Alice".to_string()),
            email: None,
        })
        .await
        .unwrap();
    let human_event = next_event_where(&mut owner_ws, Duration::from_millis(500), |event| {
        event.event_type == "principal.created" && event.payload["handle"] == "alice"
    })
    .await
    .expect("invite registration emits principal.created");
    let human: PrincipalView = serde_json::from_value(human_event.payload).unwrap();
    assert_eq!(human.id, reg.principal.id);
    assert_eq!(human.kind, alting_protocol::PrincipalKind::Human);

    let alice = anon.with_token(reg.token);
    let mut alice_ws = alice.connect_ws(0).await.unwrap();
    catch_up(&mut alice_ws).await;

    let ops = owner
        .create_channel(&CreateChannelRequest {
            name: "ops".to_string(),
            kind: ChannelKind::Private,
            topic: Some("Ops".to_string()),
            description: None,
        })
        .await
        .unwrap();
    owner
        .invite_member(ops.id.as_str(), &reg.principal.id)
        .await
        .unwrap();
    let joined = next_event_where(&mut alice_ws, Duration::from_millis(500), |event| {
        event.event_type == "channel.member_joined"
            && event.payload["principal_id"] == reg.principal.id.as_str()
    })
    .await
    .expect("channel invite emits channel.member_joined to the new member");
    assert_eq!(joined.payload["channel"]["name"], "ops");
    assert_eq!(joined.payload["channel"]["kind"], "private");
    assert_eq!(joined.payload["channel"]["is_member"], true);
    assert_eq!(joined.payload["channel_id"], ops.id.as_str());

    let dm = owner.open_dm(reg.principal.id.as_str()).await.unwrap();
    let dm_event = next_event_where(&mut alice_ws, Duration::from_millis(500), |event| {
        event.event_type == "channel.created" && event.payload["id"] == dm.id.as_str()
    })
    .await
    .expect("a new DM emits channel.created to the other member");
    assert_eq!(dm_event.payload["kind"], "dm");
    assert_eq!(dm_event.payload["created_by"], boot.principal.id.as_str());
}

async fn boot_owner(base_url: &str) -> (AltingClient, AltingClient) {
    let anon = AltingClient::new(base_url, None).unwrap();
    let boot = anon
        .bootstrap_owner(&BootstrapOwnerRequest {
            username: "dev".to_string(),
            password: "password123".to_string(),
            display_name: Some("Dev".to_string()),
            email: None,
        })
        .await
        .unwrap();
    let owner = anon.with_token(boot.token);
    (anon, owner)
}

async fn register_human(anon: &AltingClient, owner: &AltingClient, username: &str) {
    let invite = owner
        .create_invite(&CreateInviteRequest {
            max_uses: Some(2),
            expires_in_hours: Some(24),
        })
        .await
        .unwrap();
    anon.register(&RegisterRequest {
        invite_code: invite.invite.code,
        username: username.to_string(),
        password: "password123".to_string(),
        display_name: Some(username.to_string()),
        email: None,
    })
    .await
    .unwrap();
}

fn is_human_created(event: &EventEnvelope, handle: &str) -> bool {
    event.event_type == "principal.created" && event.payload["handle"] == handle
}

#[tokio::test]
async fn reconnect_replays_a_principal_created_while_disconnected() {
    let (base_url, _dir) = spawn_test_server().await;
    let (anon, owner) = boot_owner(&base_url).await;
    let mut owner_ws = owner.connect_ws(0).await.unwrap();
    catch_up(&mut owner_ws).await;
    drop(owner_ws);

    register_human(&anon, &owner, "bob").await;

    let mut owner_ws = owner.connect_ws(0).await.unwrap();
    let replayed = next_event_where(&mut owner_ws, Duration::from_secs(2), |event| {
        is_human_created(event, "bob")
    })
    .await;
    assert!(
        replayed.is_some(),
        "a socket that reconnects from an honest cursor receives the join it missed"
    );
}

#[tokio::test]
async fn acking_welcome_head_before_replay_drops_the_missed_join() {
    let (base_url, _dir) = spawn_test_server().await;
    let (anon, owner) = boot_owner(&base_url).await;
    let mut owner_ws = owner.connect_ws(0).await.unwrap();
    catch_up(&mut owner_ws).await;
    drop(owner_ws);

    register_human(&anon, &owner, "bob").await;

    let mut partial = owner.connect_ws(0).await.unwrap();
    let welcome = partial.next_frame().await.unwrap().unwrap();
    let ServerFrame::Welcome { head_seq, .. } = welcome else {
        panic!("expected welcome, got {welcome:?}");
    };
    drop(partial);

    let mut resumed = owner.connect_ws(head_seq).await.unwrap();
    let mut saw_bob = false;
    loop {
        match tokio::time::timeout(Duration::from_millis(500), resumed.next_frame()).await {
            Ok(Ok(Some(ServerFrame::Event { event }))) if is_human_created(&event, "bob") => {
                saw_bob = true;
            }
            Ok(Ok(Some(ServerFrame::CaughtUp { .. }))) => break,
            Ok(Ok(Some(_))) => {}
            _ => break,
        }
    }
    assert!(
        !saw_bob,
        "the server will not replay a join once the client has acked the welcome head"
    );

    let listed = owner.list_principals().await.unwrap();
    assert!(
        listed.principals.iter().any(|principal| principal.handle == "bob"),
        "the join is still on the member list the client can resync"
    );
}
