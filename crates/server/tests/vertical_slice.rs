use alting_core::{AltingClient, ClientError};
use alting_protocol::{
    AgentInvokePolicy, AgentReadScope, BootstrapOwnerRequest, ChannelKind, CreateAgentRequest,
    CreateChannelRequest, CreateInviteRequest, ListMessagesQuery, LoginRequest, MessageBlock,
    RegisterRequest, SearchQuery, SendMessageRequest, ServerFrame, ToolTraceStep, TraceStatus,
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

#[tokio::test]
async fn health_bootstrapped_flips_when_owner_is_claimed() {
    let (base_url, _dir) = spawn_test_server().await;
    let anon = AltingClient::new(&base_url, None).unwrap();

    let before = anon.health().await.unwrap();
    assert_eq!(before["status"], "ok");
    assert_eq!(before["bootstrapped"], false);
    assert!(before.get("human_count").is_none());

    let unclaimed_login = anon
        .login(&LoginRequest {
            username: "dev".to_string(),
            password: "nope".to_string(),
            token_name: None,
        })
        .await;
    match unclaimed_login {
        Err(ClientError::Api {
            status: 401,
            ref message,
            ..
        }) => assert_eq!(message, "This server has no owner yet."),
        other => panic!("expected unclaimed login 401, got {other:?}"),
    }

    anon.bootstrap_owner(&BootstrapOwnerRequest {
        username: "jesper".to_string(),
        password: "correct-horse-battery".to_string(),
        display_name: None,
        email: None,
    })
    .await
    .unwrap();

    let after = anon.health().await.unwrap();
    assert_eq!(after["bootstrapped"], true);
    assert!(after.get("human_count").is_none());

    let wrong_password = anon
        .login(&LoginRequest {
            username: "jesper".to_string(),
            password: "nope".to_string(),
            token_name: None,
        })
        .await;
    match wrong_password {
        Err(ClientError::Api {
            status: 401,
            ref message,
            ..
        }) => assert_eq!(message, "invalid username or password"),
        other => panic!("expected invalid password 401, got {other:?}"),
    }
}

#[tokio::test]
async fn vertical_slice_end_to_end() {
    let (base_url, _dir) = spawn_test_server().await;
    let anon = AltingClient::new(&base_url, None).unwrap();

    // 1. Bootstrap owner creates #general; second bootstrap returns 409 Conflict.
    let boot = anon
        .bootstrap_owner(&BootstrapOwnerRequest {
            username: "jesper".to_string(),
            password: "correct-horse-battery".to_string(),
            display_name: Some("Jesper".to_string()),
            email: None,
        })
        .await
        .unwrap();
    assert_eq!(boot.principal.handle, "jesper");
    assert!(boot.token.starts_with("alt_tok_"));

    let second_boot = anon
        .bootstrap_owner(&BootstrapOwnerRequest {
            username: "intruder".to_string(),
            password: "another-password".to_string(),
            display_name: None,
            email: None,
        })
        .await;
    assert!(matches!(
        second_boot,
        Err(ClientError::Api { status: 409, .. })
    ));

    let owner = anon.with_token(boot.token);
    let channels = owner.list_channels().await.unwrap();
    assert!(channels
        .channels
        .iter()
        .any(|c| c.name.as_deref() == Some("general")));

    // 2. Invite creation + user registration without email + login.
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
            password: "alice-password-123".to_string(),
            display_name: Some("Alice".to_string()),
            email: None,
        })
        .await
        .unwrap();
    assert_eq!(reg.principal.handle, "alice");

    let alice_login = anon
        .login(&LoginRequest {
            username: "alice".to_string(),
            password: "alice-password-123".to_string(),
            token_name: None,
        })
        .await
        .unwrap();
    let alice = anon.with_token(alice_login.token);

    // 3. Bot creation (@friday, AllPublic, Everyone): can read & post in #general without explicit invite,
    //    can post MessageBlock::ToolTrace, and is denied access to private #secret until invited.
    let bot_res = owner
        .create_agent(&CreateAgentRequest {
            handle: "friday".to_string(),
            display_name: Some("Friday".to_string()),
            description: Some("GCP and GitHub helper".to_string()),
            read_scope: AgentReadScope::AllPublic,
            invoke_policy: AgentInvokePolicy::Everyone,
            trusted_callers: None,
            scopes: None,
        })
        .await
        .unwrap();
    assert_eq!(bot_res.agent.principal.handle, "friday");
    assert_eq!(bot_res.agent.owner_human_id, boot.principal.id);
    let friday = anon.with_token(bot_res.token);

    // Bot can read #general without explicit join
    let general_msgs = friday
        .list_messages("general", &ListMessagesQuery::default())
        .await
        .unwrap();
    assert!(general_msgs.messages.is_empty());

    // Owner creates private #secret channel
    let secret_ch = owner
        .create_channel(&CreateChannelRequest {
            name: "secret".to_string(),
            kind: ChannelKind::Private,
            topic: Some("Private ops".to_string()),
            description: None,
        })
        .await
        .unwrap();

    // Bot cannot read or post in #secret before being invited
    let denied_read = friday
        .list_messages(secret_ch.id.as_str(), &ListMessagesQuery::default())
        .await;
    assert!(matches!(
        denied_read,
        Err(ClientError::Api { status: 403, .. })
    ));

    owner
        .send_message(
            secret_ch.id.as_str(),
            &SendMessageRequest {
                body: "supersecret rotated deploy token".to_string(),
                thread_root_id: None,
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();

    // Search before invite must NOT leak #secret to @friday
    let pre_invite_search = friday
        .search_messages(&SearchQuery {
            q: "supersecret".to_string(),
            channel_id: None,
            limit: None,
        })
        .await
        .unwrap();
    assert!(pre_invite_search.hits.is_empty());

    // Invite @friday to #secret -> now allowed
    owner
        .invite_member(secret_ch.id.as_str(), &bot_res.agent.principal.id)
        .await
        .unwrap();
    let secret_msgs = friday
        .list_messages(secret_ch.id.as_str(), &ListMessagesQuery::default())
        .await
        .unwrap();
    assert_eq!(secret_msgs.messages.len(), 1);

    // 4. Thread replies increment reply_count & client_nonce prevents duplicates on retry.
    let root = alice
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Hey @friday can you check Cloud Run logs?".to_string(),
                thread_root_id: None,
                client_nonce: Some("nonce-1".to_string()),
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();

    let root_dup = alice
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Hey @friday can you check Cloud Run logs?".to_string(),
                thread_root_id: None,
                client_nonce: Some("nonce-1".to_string()),
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(root.id, root_dup.id);

    let bot_reply = friday
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Checked `alting-api` Cloud Run revision — 0 errors.".to_string(),
                thread_root_id: Some(root.id.clone()),
                client_nonce: None,
                blocks: vec![MessageBlock::ToolTrace {
                    title: "Inspected Cloud Run logs".to_string(),
                    status: TraceStatus::Completed,
                    steps: vec![ToolTraceStep {
                        name: "gcloud_logging_read".to_string(),
                        summary: "Read 25 entries".to_string(),
                        duration_ms: Some(180),
                        status: TraceStatus::Completed,
                    }],
                }],
            },
        )
        .await
        .unwrap();
    assert_eq!(bot_reply.blocks.len(), 1);

    let general_after = alice
        .list_messages("general", &ListMessagesQuery::default())
        .await
        .unwrap();
    assert_eq!(general_after.messages.len(), 1);
    assert_eq!(general_after.messages[0].reply_count, 1);

    // 5. WebSocket gap-free catch-up across disconnect/reconnect.
    let mut ws1 = alice.connect_ws(0).await.unwrap();
    match ws1.next_frame().await.unwrap().unwrap() {
        ServerFrame::Welcome { .. } => {}
        other => panic!("expected Welcome, got {other:?}"),
    }
    let caught_up_seq;
    loop {
        match ws1.next_frame().await.unwrap().unwrap() {
            ServerFrame::Event { .. } => {}
            ServerFrame::CaughtUp { head_seq } => {
                caught_up_seq = head_seq;
                break;
            }
            other => panic!("unexpected frame during initial catch-up: {other:?}"),
        }
    }
    ws1.close().await.unwrap();

    // Send a new message while Alice is disconnected
    let missed_msg = owner
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Welcome to Alting!".to_string(),
                thread_root_id: None,
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();

    // Reconnect with last_seq = caught_up_seq -> receives only the missed event
    let mut ws2 = alice.connect_ws(caught_up_seq).await.unwrap();
    match ws2.next_frame().await.unwrap().unwrap() {
        ServerFrame::Welcome { .. } => {}
        other => panic!("expected Welcome, got {other:?}"),
    }
    let mut replayed = Vec::new();
    loop {
        match ws2.next_frame().await.unwrap().unwrap() {
            ServerFrame::Event { event } => replayed.push(event),
            ServerFrame::CaughtUp { .. } => break,
            other => panic!("unexpected frame during reconnect catch-up: {other:?}"),
        }
    }
    assert_eq!(replayed.len(), 1);
    assert_eq!(replayed[0].event_type, "message.created");
    assert_eq!(replayed[0].payload["id"], missed_msg.id.as_str());
    ws2.close().await.unwrap();

    // 6. FTS5 search respects channel authorization.
    let alice_search_secret = alice
        .search_messages(&SearchQuery {
            q: "supersecret".to_string(),
            channel_id: None,
            limit: None,
        })
        .await
        .unwrap();
    assert!(alice_search_secret.hits.is_empty());

    let alice_search_public = alice
        .search_messages(&SearchQuery {
            q: "Welcome".to_string(),
            channel_id: None,
            limit: None,
        })
        .await
        .unwrap();
    assert_eq!(alice_search_public.hits.len(), 1);
    assert_eq!(alice_search_public.hits[0].message.id, missed_msg.id);

    let alice_search_alting = alice
        .search_messages(&SearchQuery {
            q: "Alting".to_string(),
            channel_id: None,
            limit: None,
        })
        .await
        .unwrap();
    assert_eq!(alice_search_alting.hits.len(), 2);

    // 7. Emoji reactions appear on MessageView across list_messages, get_thread, search_messages, list_pins, and WS message.updated.
    let mut ws_rx = alice.connect_ws(caught_up_seq).await.unwrap();
    loop {
        if matches!(
            ws_rx.next_frame().await.unwrap().unwrap(),
            ServerFrame::CaughtUp { .. }
        ) {
            break;
        }
    }

    owner.pin_message(&root.id).await.unwrap();
    let after_first = owner.add_reaction(&root.id, "👍").await.unwrap();
    assert_eq!(after_first.reactions.len(), 1);
    assert_eq!(after_first.reactions[0].emoji, "👍");
    assert_eq!(after_first.reactions[0].count, 1);

    let after_second = alice.add_reaction(&root.id, "👍").await.unwrap();
    assert_eq!(after_second.reactions[0].count, 2);
    let after_rocket = alice.add_reaction(&root.id, "🚀").await.unwrap();
    assert_eq!(after_rocket.reactions.len(), 2);
    assert_eq!(after_rocket.reactions[0].emoji, "👍");
    assert_eq!(after_rocket.reactions[1].emoji, "🚀");

    // Verify WS delivered message.updated with reactions populated
    let updated_ws_msg = loop {
        if let ServerFrame::Event { event } = ws_rx.next_frame().await.unwrap().unwrap() {
            if event.event_type == "message.updated"
                && event.payload["id"] == root.id.as_str()
                && event.payload["reactions"].as_array().map(|a| a.len()) == Some(2)
            {
                break event.payload;
            }
        }
    };
    assert_eq!(updated_ws_msg["reactions"][0]["emoji"], "👍");
    assert_eq!(updated_ws_msg["reactions"][0]["count"], 2);
    ws_rx.close().await.unwrap();

    // Verify list_messages, get_thread, search_messages, and list_pins all attach reactions
    let listed = alice
        .list_messages("general", &ListMessagesQuery::default())
        .await
        .unwrap();
    let listed_root = listed.messages.iter().find(|m| m.id == root.id).unwrap();
    assert_eq!(listed_root.reactions.len(), 2);
    assert_eq!(listed_root.reactions[0].count, 2);

    let thread = alice.get_thread(&root.id, None).await.unwrap();
    assert_eq!(thread.root_message.reactions.len(), 2);

    let searched = alice
        .search_messages(&SearchQuery {
            q: "Cloud Run".to_string(),
            channel_id: None,
            limit: None,
        })
        .await
        .unwrap();
    let search_root = searched
        .hits
        .iter()
        .find(|h| h.message.id == root.id)
        .unwrap();
    assert_eq!(search_root.message.reactions.len(), 2);

    let pins = alice.list_pins("general").await.unwrap();
    let pinned_root = pins.pins.iter().find(|m| m.id == root.id).unwrap();
    assert_eq!(pinned_root.reactions.len(), 2);

    let after_remove = owner.remove_reaction(&root.id, "👍").await.unwrap();
    assert_eq!(after_remove.reactions[0].count, 1);

    // 8. list_principals and 1:1 DMs with dynamic per-caller @handle display name.
    let principals = alice.list_principals().await.unwrap();
    assert_eq!(principals.principals.len(), 3);
    assert!(principals.principals.iter().any(|p| p.handle == "jesper"));
    assert!(principals.principals.iter().any(|p| p.handle == "alice"));
    assert!(principals.principals.iter().any(|p| p.handle == "friday"));

    let dm_from_alice = alice.open_dm("@friday").await.unwrap();
    assert_eq!(dm_from_alice.kind, ChannelKind::Dm);
    assert_eq!(dm_from_alice.name.as_deref(), Some("@friday"));

    let dm_from_friday = friday.open_dm("@alice").await.unwrap();
    assert_eq!(dm_from_friday.id, dm_from_alice.id);
    assert_eq!(dm_from_friday.name.as_deref(), Some("@alice"));

    let alice_channels = alice.list_channels().await.unwrap();
    let alice_dm = alice_channels
        .channels
        .iter()
        .find(|c| c.id == dm_from_alice.id)
        .unwrap();
    assert_eq!(alice_dm.name.as_deref(), Some("@friday"));

    let friday_channels = friday.list_channels().await.unwrap();
    let friday_dm = friday_channels
        .channels
        .iter()
        .find(|c| c.id == dm_from_alice.id)
        .unwrap();
    assert_eq!(friday_dm.name.as_deref(), Some("@alice"));
}
