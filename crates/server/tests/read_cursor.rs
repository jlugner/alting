use alting_core::AltingClient;
use alting_protocol::{
    BootstrapOwnerRequest, CreateInviteRequest, ListMessagesQuery, LoginRequest, RegisterRequest,
    SendMessageRequest,
};
use alting_server::db::init_db;
use alting_server::{build_router, AppState};
use serde_json::Value;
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

fn channel_unread(channels: &Value, name: &str) -> u64 {
    let channels = channels["channels"].as_array().expect("channels array");
    let channel = channels
        .iter()
        .find(|channel| channel["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("missing channel {name} in {channels:?}"));
    channel["unread_count"]
        .as_u64()
        .unwrap_or_else(|| panic!("channel {name} has no unread_count: {channel}"))
}

async fn fresh_channels(base_url: &str, token: &str) -> Value {
    let response = reqwest::Client::new()
        .get(format!("{base_url}/api/v1/channels"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success(), "{}", response.status());
    response.json().await.unwrap()
}

async fn mark_read(base_url: &str, token: &str, channel_id: &str) {
    let response = reqwest::Client::new()
        .post(format!("{base_url}/api/v1/channels/{channel_id}/read"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert!(
        response.status().is_success(),
        "mark-read failed: {}",
        response.status()
    );
}

fn send(body: &str, thread_root_id: Option<alting_protocol::MessageId>) -> SendMessageRequest {
    SendMessageRequest {
        body: body.to_string(),
        thread_root_id,
        client_nonce: None,
        blocks: Vec::new(),
    }
}

#[tokio::test]
async fn read_state_persists_across_a_fresh_client_load() {
    let (base_url, _dir) = spawn_test_server().await;
    let anon = AltingClient::new(&base_url, None).unwrap();
    let owner_boot = anon
        .bootstrap_owner(&BootstrapOwnerRequest {
            username: "jesper".to_string(),
            password: "correct-horse-battery".to_string(),
            display_name: Some("Jesper".to_string()),
            email: None,
        })
        .await
        .unwrap();
    let owner = anon.with_token(owner_boot.token.clone());

    let invite = owner
        .create_invite(&CreateInviteRequest {
            max_uses: Some(1),
            expires_in_hours: Some(24),
        })
        .await
        .unwrap();
    let alice_reg = anon
        .register(&RegisterRequest {
            invite_code: invite.invite.code,
            username: "alice".to_string(),
            password: "alice-password-123".to_string(),
            display_name: None,
            email: None,
        })
        .await
        .unwrap();
    let alice = anon.with_token(alice_reg.token.clone());

    let dm = owner.open_dm("alice").await.unwrap();
    for n in 1..=5 {
        alice
            .send_message(dm.id.as_str(), &send(&format!("dm {n}"), None))
            .await
            .unwrap();
    }
    owner
        .send_message(dm.id.as_str(), &send("my own dm", None))
        .await
        .unwrap();
    let listed = alice
        .list_messages(dm.id.as_str(), &ListMessagesQuery::default())
        .await
        .unwrap();
    let root_id = listed.messages[0].id.clone();
    alice
        .send_message(dm.id.as_str(), &send("thread reply", Some(root_id)))
        .await
        .unwrap();

    let before = fresh_channels(&base_url, &owner_boot.token).await;
    assert!(before["head_seq"].as_i64().unwrap_or(0) > 0);
    assert_eq!(channel_unread(&before, "@alice"), 5);
    assert_eq!(channel_unread(&before, "general"), 0);

    alice
        .send_message("general", &send("hello general", None))
        .await
        .unwrap();
    alice
        .send_message("general", &send("second general", None))
        .await
        .unwrap();
    owner
        .send_message("general", &send("owner general", None))
        .await
        .unwrap();

    let with_channel = fresh_channels(&base_url, &owner_boot.token).await;
    assert_eq!(channel_unread(&with_channel, "@alice"), 5);
    assert_eq!(channel_unread(&with_channel, "general"), 2);

    let dm_id = with_channel["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|channel| channel["name"].as_str() == Some("@alice"))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let general_id = with_channel["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|channel| channel["name"].as_str() == Some("general"))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    mark_read(&base_url, &owner_boot.token, &dm_id).await;
    mark_read(&base_url, &owner_boot.token, &general_id).await;

    let fresh_login = anon
        .login(&LoginRequest {
            username: "jesper".to_string(),
            password: "correct-horse-battery".to_string(),
            token_name: Some("fresh-tui".to_string()),
        })
        .await
        .unwrap();
    let after_read = fresh_channels(&base_url, &fresh_login.token).await;
    assert_eq!(channel_unread(&after_read, "@alice"), 0);
    assert_eq!(channel_unread(&after_read, "general"), 0);

    let fresh_owner = anon.with_token(fresh_login.token.clone());
    fresh_owner
        .send_message(dm.id.as_str(), &send("still mine", None))
        .await
        .unwrap();
    fresh_owner
        .send_message("general", &send("still mine in general", None))
        .await
        .unwrap();
    let after_own = fresh_channels(&base_url, &fresh_login.token).await;
    assert_eq!(channel_unread(&after_own, "@alice"), 0);
    assert_eq!(channel_unread(&after_own, "general"), 0);

    alice
        .send_message(dm.id.as_str(), &send("one more", None))
        .await
        .unwrap();
    let one_new = fresh_channels(&base_url, &fresh_login.token).await;
    assert_eq!(channel_unread(&one_new, "@alice"), 1);
    assert_eq!(channel_unread(&one_new, "general"), 0);

    mark_read(&base_url, &fresh_login.token, &dm_id).await;
    let cleared_again = fresh_channels(&base_url, &fresh_login.token).await;
    assert_eq!(channel_unread(&cleared_again, "@alice"), 0);

    let owner = anon.with_token(fresh_login.token.clone());
    let random = owner
        .create_channel(&alting_protocol::CreateChannelRequest {
            name: "random".to_string(),
            kind: alting_protocol::ChannelKind::Public,
            topic: None,
            description: None,
        })
        .await
        .unwrap();
    owner
        .send_message(random.id.as_str(), &send("owners only", None))
        .await
        .unwrap();
    alice
        .send_message(random.id.as_str(), &send("alice in public", None))
        .await
        .unwrap();
    let public_before = fresh_channels(&base_url, &fresh_login.token).await;
    assert_eq!(channel_unread(&public_before, "random"), 1);
    mark_read(&base_url, &fresh_login.token, random.id.as_str()).await;
    let public_after = fresh_channels(&base_url, &fresh_login.token).await;
    assert_eq!(channel_unread(&public_after, "random"), 0);

    let alice_before = fresh_channels(&base_url, &alice_reg.token).await;
    assert_eq!(channel_unread(&alice_before, "random"), 1);
    mark_read(&base_url, &alice_reg.token, random.id.as_str()).await;
    let alice_login = anon
        .login(&LoginRequest {
            username: "alice".to_string(),
            password: "alice-password-123".to_string(),
            token_name: Some("fresh-alice".to_string()),
        })
        .await
        .unwrap();
    let alice_after = fresh_channels(&base_url, &alice_login.token).await;
    assert_eq!(channel_unread(&alice_after, "random"), 0);
}
