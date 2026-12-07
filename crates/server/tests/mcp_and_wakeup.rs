use alting_core::{AltingClient, ClientError};
use alting_protocol::{
    AgentInvokePolicy, AgentReadScope, BootstrapOwnerRequest, CallerTrustTier, CreateAgentRequest,
    CreateInviteRequest, PromptId, RegisterRequest, ResolvePromptRequest, SendMessageRequest,
    ServerFrame, UpdateAgentRequest, WaitEventsQuery, WakeReason,
};
use alting_server::db::init_db;
use alting_server::{build_router, AppState};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::Router;
use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::Mutex;

type HmacSha256 = Hmac<Sha256>;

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

async fn mcp_call(
    http: &reqwest::Client,
    base_url: &str,
    token: &str,
    session_id: Option<&str>,
    body: Value,
) -> (Option<String>, Value) {
    let mut req = http
        .post(format!("{base_url}/mcp"))
        .bearer_auth(token)
        .json(&body);
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    let resp = req.send().await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let sid = resp
        .headers()
        .get("Mcp-Session-Id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let json: Value = resp.json().await.unwrap();
    (sid, json)
}

#[derive(Clone, Default)]
struct WebhookCapture {
    deliveries: Arc<Mutex<Vec<(Option<String>, Option<String>, String)>>>,
}

async fn webhook_sink(
    State(capture): State<WebhookCapture>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    let sig = headers
        .get("X-Alting-Signature")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let hub_sig = headers
        .get("X-Hub-Signature-256")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let text = String::from_utf8_lossy(&body).to_string();
    capture.deliveries.lock().await.push((sig, hub_sig, text));
    StatusCode::OK
}

fn hmac_hex(secret: &str, payload: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(payload.as_bytes());
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn verify_hmac(secret: &str, body: &str, sig_header: &str) -> bool {
    let Some(hex_sig) = sig_header.strip_prefix("sha256=") else {
        return false;
    };
    hmac_hex(secret, body) == hex_sig
}

fn verify_hub_signature(secret: &str, body: &str, header: &str) -> bool {
    let Some(rest) = header.strip_prefix("t=") else {
        return false;
    };
    let Some((t, v1)) = rest.split_once(",v1=") else {
        return false;
    };
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Ok(secs) = t.parse::<u64>() else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if secs.abs_diff(now) > 120 {
        return false;
    }
    hmac_hex(secret, &format!("{t}.{body}")) == v1
}

#[tokio::test]
async fn mcp_ask_human_wakeups_webhooks_and_loop_guard() {
    let (base_url, _dir) = spawn_test_server().await;
    let http = reqwest::Client::new();
    let anon = AltingClient::new(&base_url, None).unwrap();

    // Bootstrap owner @jesper and register colleague @alice
    let boot = anon
        .bootstrap_owner(&BootstrapOwnerRequest {
            username: "jesper".to_string(),
            password: "correct-horse-battery".to_string(),
            display_name: Some("Jesper".to_string()),
            email: None,
        })
        .await
        .unwrap();
    let owner = anon.with_token(boot.token.clone());

    let invite = owner
        .create_invite(&CreateInviteRequest {
            max_uses: Some(5),
            expires_in_hours: Some(24),
        })
        .await
        .unwrap();
    let alice_reg = anon
        .register(&RegisterRequest {
            invite_code: invite.invite.code,
            username: "alice".to_string(),
            password: "alice-password-123".to_string(),
            display_name: Some("Alice".to_string()),
            email: None,
        })
        .await
        .unwrap();
    let alice = anon.with_token(alice_reg.token);

    // Create @open-bot (everyone + signed webhook) and @owner-bot (owner_only)
    let capture = WebhookCapture::default();
    let sink_app = Router::new()
        .route("/hook", post(webhook_sink))
        .with_state(capture.clone());
    let sink_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sink_addr = sink_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(sink_listener, sink_app).await.unwrap();
    });
    let webhook_url = format!("http://{sink_addr}/hook");
    let webhook_secret = "super_secret_hmac_key";

    let open_bot_res = owner
        .create_agent(&CreateAgentRequest {
            handle: "open-bot".to_string(),
            display_name: Some("Open Bot".to_string()),
            description: Some("Shared Grok/Cloud helper".to_string()),
            read_scope: AgentReadScope::AllPublic,
            invoke_policy: AgentInvokePolicy::Everyone,
            trusted_callers: None,
            scopes: None,
        })
        .await
        .unwrap();
    owner
        .update_agent(
            "open-bot",
            &UpdateAgentRequest {
                webhook_url: Some(Some(webhook_url)),
                webhook_secret: Some(Some(webhook_secret.to_string())),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let owner_bot_res = owner
        .create_agent(&CreateAgentRequest {
            handle: "owner-bot".to_string(),
            display_name: Some("Owner Bot".to_string()),
            description: Some("Personal ops claw".to_string()),
            read_scope: AgentReadScope::AllPublic,
            invoke_policy: AgentInvokePolicy::OwnerOnly,
            trusted_callers: None,
            scopes: None,
        })
        .await
        .unwrap();

    let open_bot_token = open_bot_res.token.clone();
    let open_bot = anon.with_token(open_bot_token.clone());
    let owner_bot = anon.with_token(owner_bot_res.token.clone());

    // 1. Remote Streamable HTTP /mcp: initialize, tools/list, whoami, send_message, pin_message, resources/read
    let (sid, init_json) = mcp_call(
        &http,
        &base_url,
        &open_bot_token,
        None,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }),
    )
    .await;
    let sid = sid.expect("Mcp-Session-Id header");
    assert_eq!(init_json["result"]["serverInfo"]["name"], "alting");

    let (_, list_json) = mcp_call(
        &http,
        &base_url,
        &open_bot_token,
        Some(&sid),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    )
    .await;
    assert_eq!(list_json["result"]["tools"].as_array().unwrap().len(), 20);

    let (_, principals_json) = mcp_call(
        &http,
        &base_url,
        &open_bot_token,
        Some(&sid),
        json!({
            "jsonrpc": "2.0",
            "id": 201,
            "method": "tools/call",
            "params": { "name": "list_principals", "arguments": {} }
        }),
    )
    .await;
    let principals_text = principals_json["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(principals_text.contains("\"handle\": \"jesper\""));
    assert!(principals_text.contains("\"handle\": \"alice\""));
    assert!(principals_text.contains("\"handle\": \"open-bot\""));

    let (_, dm_json) = mcp_call(
        &http,
        &base_url,
        &open_bot_token,
        Some(&sid),
        json!({
            "jsonrpc": "2.0",
            "id": 202,
            "method": "tools/call",
            "params": {
                "name": "open_dm",
                "arguments": { "target_principal": "@alice" }
            }
        }),
    )
    .await;
    assert_eq!(dm_json["result"]["isError"], false);
    let dm_payload: Value =
        serde_json::from_str(dm_json["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(dm_payload["channel"]["kind"], "dm");
    assert_eq!(dm_payload["channel"]["name"], "@alice");

    let (_, whoami_json) = mcp_call(
        &http,
        &base_url,
        &open_bot_token,
        Some(&sid),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "whoami", "arguments": {} }
        }),
    )
    .await;
    let whoami_text = whoami_json["result"]["content"][0]["text"].as_str().unwrap();
    assert!(whoami_text.contains("\"handle\": \"open-bot\""));

    let (_, send_json) = mcp_call(
        &http,
        &base_url,
        &open_bot_token,
        Some(&sid),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "send_message",
                "arguments": { "channel": "#general", "body": "Runbook: always verify staging first." }
            }
        }),
    )
    .await;
    let sent_payload: Value =
        serde_json::from_str(send_json["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let msg_id = sent_payload["message"]["id"].as_str().unwrap().to_string();

    let (_, pin_json) = mcp_call(
        &http,
        &base_url,
        &open_bot_token,
        Some(&sid),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "pin_message", "arguments": { "message_id": msg_id } }
        }),
    )
    .await;
    assert_eq!(pin_json["result"]["isError"], false);

    let (_, pins_res_json) = mcp_call(
        &http,
        &base_url,
        &open_bot_token,
        Some(&sid),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "resources/read",
            "params": { "uri": "chat://channels/general/pins" }
        }),
    )
    .await;
    let pins_text = pins_res_json["result"]["contents"][0]["text"]
        .as_str()
        .unwrap();
    assert!(pins_text.contains("Runbook: always verify staging first."));

    // 2. Owner-locked ask_human(wait: true): non-owner rejected with 403, owner resolves and unblocks MCP call
    let http_clone = http.clone();
    let base_clone = base_url.clone();
    let bot_tok_clone = open_bot_token.clone();
    let sid_clone = sid.clone();
    let ask_handle = tokio::spawn(async move {
        mcp_call(
            &http_clone,
            &base_clone,
            &bot_tok_clone,
            Some(&sid_clone),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "ask_human",
                    "arguments": {
                        "channel": "general",
                        "question": "Approve staging GCP deploy?",
                        "target_principal": "@jesper",
                        "wait": true,
                        "timeout_secs": 15
                    }
                }
            }),
        )
        .await
    });

    // Wait briefly for prompt message to be created in #general
    let mut prompt_id_opt: Option<PromptId> = None;
    for _ in 0..30 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let msgs = owner
            .list_messages("general", &Default::default())
            .await
            .unwrap();
        for m in msgs.messages {
            for b in m.blocks {
                if let alting_protocol::MessageBlock::InteractivePrompt { prompt_id, .. } = b {
                    prompt_id_opt = Some(prompt_id);
                }
            }
        }
        if prompt_id_opt.is_some() {
            break;
        }
    }
    let prompt_id = prompt_id_opt.expect("interactive prompt created in #general");

    // Non-owner @alice must get 403 Forbidden
    let alice_try = alice
        .resolve_prompt(
            &prompt_id,
            &ResolvePromptRequest {
                selected_options: vec!["approve".to_string()],
                comment: None,
            },
        )
        .await;
    assert!(matches!(
        alice_try,
        Err(ClientError::Api { status: 403, .. })
    ));

    // Owner @jesper resolves -> unblocks ask_human MCP tool call
    owner
        .resolve_prompt(
            &prompt_id,
            &ResolvePromptRequest {
                selected_options: vec!["approve".to_string()],
                comment: Some("Ship it!".to_string()),
            },
        )
        .await
        .unwrap();

    let (_, ask_resp) = ask_handle.await.unwrap();
    let ask_result: Value =
        serde_json::from_str(ask_resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ask_result["status"], "resolved");
    assert_eq!(ask_result["resolution"]["selected_options"][0], "approve");
    assert_eq!(ask_result["resolution"]["comment"], "Ship it!");

    // 3. invoke_policy, CallerTrustTier, WS WakeTrigger, and HMAC-SHA256 webhook
    let mut open_ws = open_bot.connect_ws(0).await.unwrap();
    loop {
        if matches!(
            open_ws.next_frame().await.unwrap().unwrap(),
            ServerFrame::CaughtUp { .. }
        ) {
            break;
        }
    }

    // @alice mentions BOTH @owner-bot (owner_only) and @open-bot (everyone)
    alice
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Hey @owner-bot and @open-bot, check prod health!".to_string(),
                thread_root_id: None,
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();

    // @owner-bot must NOT receive a wake event from @alice
    let owner_bot_wait = owner_bot
        .wait_events(&WaitEventsQuery {
            after_seq: Some(0),
            consumer_name: None,
            timeout_secs: Some(1),
        })
        .await
        .unwrap();
    assert!(owner_bot_wait.events.is_empty());

    // @open-bot receives WS WakeTrigger with CallerTrustTier::Member
    let wake_frame = loop {
        match open_ws.next_frame().await.unwrap().unwrap() {
            ServerFrame::WakeTrigger { trigger } => break trigger,
            _ => {}
        }
    };
    assert_eq!(wake_frame.reason, WakeReason::Mention);
    assert_eq!(wake_frame.caller_handle, "alice");
    assert_eq!(wake_frame.caller_trust_tier, CallerTrustTier::Member);

    // Webhook sink also received HMAC-SHA256 signed POSTs (PromptResolved + Mention)
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    {
        let deliveries = capture.deliveries.lock().await;
        assert!(
            deliveries.len() >= 2,
            "expected prompt_resolved and mention webhook deliveries, got {}",
            deliveries.len()
        );
        for (sig, hub_sig, body_str) in deliveries.iter() {
            let sig_str = sig.as_deref().expect("X-Alting-Signature header");
            let hub_sig_str = hub_sig.as_deref().expect("X-Hub-Signature-256 header");
            assert!(verify_hmac(webhook_secret, body_str, sig_str));
            assert!(
                verify_hub_signature(webhook_secret, body_str, hub_sig_str),
                "X-Hub-Signature-256 {hub_sig_str}"
            );
        }
        assert!(deliveries
            .iter()
            .any(|(_, _, b)| b.contains("prompt_resolved")));
        assert!(deliveries
            .iter()
            .any(|(_, _, b)| b.contains("check prod health")));
    }

    // Owner @jesper mentions @owner-bot -> DOES wake with CallerTrustTier::Owner
    owner
        .send_message(
            "general",
            &SendMessageRequest {
                body: "@owner-bot run diagnostics".to_string(),
                thread_root_id: None,
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();
    let owner_wake = owner_bot
        .wait_events(&WaitEventsQuery {
            after_seq: Some(0),
            consumer_name: None,
            timeout_secs: Some(2),
        })
        .await
        .unwrap();
    assert_eq!(owner_wake.events.len(), 1);
    assert_eq!(owner_wake.events[0].caller_trust_tier, CallerTrustTier::Owner);

    // 4. Runaway loop guard: max_auto_turns = 3 prevents 4th consecutive bot-to-bot wake
    let loop_root = owner
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Loop test root".to_string(),
                thread_root_id: None,
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();

    // Update @owner-bot to Everyone so bots can mention each other in this thread
    owner
        .update_agent(
            "owner-bot",
            &UpdateAgentRequest {
                invoke_policy: Some(AgentInvokePolicy::Everyone),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let mut last_seq_open = wake_frame.seq;
    // Turn 1: owner-bot -> @open-bot (allowed, consecutive = 1)
    owner_bot
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Turn 1 @open-bot".to_string(),
                thread_root_id: Some(loop_root.id.clone()),
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();
    // Turn 2: open-bot -> @owner-bot (allowed, consecutive = 2)
    open_bot
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Turn 2 @owner-bot".to_string(),
                thread_root_id: Some(loop_root.id.clone()),
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();
    // Turn 3: owner-bot -> @open-bot (allowed, consecutive = 3 <= max_auto_turns)
    owner_bot
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Turn 3 @open-bot".to_string(),
                thread_root_id: Some(loop_root.id.clone()),
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();

    // Drain the 2 allowed wakeups for @open-bot
    let open_wakes = open_bot
        .wait_events(&WaitEventsQuery {
            after_seq: Some(last_seq_open),
            consumer_name: None,
            timeout_secs: Some(2),
        })
        .await
        .unwrap();
    assert_eq!(open_wakes.events.len(), 2);
    last_seq_open = open_wakes.events.last().unwrap().seq;

    // Turn 4: open-bot -> @owner-bot (consecutive = 4 > 3 -> suppressed!)
    let owner_seq_before_turn4 = owner_wake.events[0].seq + 100; // Wait using current wait check
    let drain_owner = owner_bot
        .wait_events(&WaitEventsQuery {
            after_seq: Some(owner_wake.events[0].seq),
            consumer_name: None,
            timeout_secs: Some(1),
        })
        .await
        .unwrap();
    let seq_after_turn2 = drain_owner
        .events
        .last()
        .map(|e| e.seq)
        .unwrap_or(owner_seq_before_turn4);

    open_bot
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Turn 4 @owner-bot should be suppressed".to_string(),
                thread_root_id: Some(loop_root.id.clone()),
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();

    let suppressed_wait = owner_bot
        .wait_events(&WaitEventsQuery {
            after_seq: Some(seq_after_turn2),
            consumer_name: None,
            timeout_secs: Some(1),
        })
        .await
        .unwrap();
    assert!(
        suppressed_wait.events.is_empty(),
        "4th consecutive bot turn should be suppressed by loop guard"
    );

    // And Turn 5 from owner-bot -> @open-bot is also suppressed
    owner_bot
        .send_message(
            "general",
            &SendMessageRequest {
                body: "Turn 5 @open-bot should also be suppressed".to_string(),
                thread_root_id: Some(loop_root.id),
                client_nonce: None,
                blocks: Vec::new(),
            },
        )
        .await
        .unwrap();
    let suppressed_open = open_bot
        .wait_events(&WaitEventsQuery {
            after_seq: Some(last_seq_open),
            consumer_name: None,
            timeout_secs: Some(1),
        })
        .await
        .unwrap();
    assert!(suppressed_open.events.is_empty());

    open_ws.close().await.unwrap();
}
