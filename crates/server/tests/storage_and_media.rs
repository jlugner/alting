use alting_core::{AltingClient, ClientError};
use alting_protocol::{
    AgentInvokePolicy, AgentReadScope, BootstrapOwnerRequest, ChannelKind, CreateAgentRequest,
    CreateChannelRequest, CreateInviteRequest, ListMessagesQuery, MessageBlock, RegisterRequest,
    ReleaseManifestView, SendMessageRequest, UpdateAgentRequest, UpdateProfileRequest,
};
use alting_server::db::init_db;
use alting_server::storage::{BlobStore, S3Config, StorageBackendKind};
use alting_server::{build_router, AppState};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::routing::any;
use axum::Router;
use std::collections::HashMap;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::sync::Mutex;

async fn spawn_server_with_storage(
    storage: Arc<BlobStore>,
    max_upload_bytes: usize,
) -> (String, TempDir) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let pool = init_db(db_path.to_str().unwrap()).await.unwrap();
    let app = build_router(AppState::with_storage(pool, storage, max_upload_bytes));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), dir)
}

#[derive(Clone, Default)]
struct MockS3State {
    objects: Arc<Mutex<HashMap<String, (String, Vec<u8>)>>>,
    requests: Arc<Mutex<Vec<RecordedS3Request>>>,
}

#[derive(Debug, Clone)]
struct RecordedS3Request {
    method: String,
    path: String,
    authorization: Option<String>,
    amz_date: Option<String>,
    content_sha256: Option<String>,
    content_type: Option<String>,
    host: Option<String>,
}

async fn mock_s3_handler(
    State(state): State<MockS3State>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let path = uri.path().to_string();
    let authorization = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let amz_date = headers
        .get("x-amz-date")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let content_sha256 = headers
        .get("x-amz-content-sha256")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let host = headers
        .get("host")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    state.requests.lock().await.push(RecordedS3Request {
        method: method.as_str().to_string(),
        path: path.clone(),
        authorization,
        amz_date,
        content_sha256,
        content_type: content_type.clone(),
        host,
    });

    let mut objects = state.objects.lock().await;
    match method {
        Method::PUT => {
            let ct = content_type.unwrap_or_else(|| "application/octet-stream".to_string());
            objects.insert(path, (ct, body.to_vec()));
            (StatusCode::OK, HeaderMap::new(), Vec::new())
        }
        Method::GET => match objects.get(&path) {
            Some((ct, data)) => {
                let mut resp_headers = HeaderMap::new();
                if let Ok(val) = ct.parse() {
                    resp_headers.insert("content-type", val);
                }
                (StatusCode::OK, resp_headers, data.clone())
            }
            None => (StatusCode::NOT_FOUND, HeaderMap::new(), b"NoSuchKey".to_vec()),
        },
        Method::DELETE => {
            objects.remove(&path);
            (StatusCode::NO_CONTENT, HeaderMap::new(), Vec::new())
        }
        _ => (StatusCode::METHOD_NOT_ALLOWED, HeaderMap::new(), Vec::new()),
    }
}

#[tokio::test]
async fn local_attachments_acl_limits_avatars_and_attachment_only_messages() {
    let uploads_dir = TempDir::new().unwrap();
    let store = Arc::new(BlobStore::local(uploads_dir.path()));
    let (base_url, _db_dir) = spawn_server_with_storage(store, 2048).await;

    let anon = AltingClient::new(&base_url, None).unwrap();
    let health = anon.health().await.unwrap();
    assert_eq!(health["storage_backend"], "local");
    assert_eq!(health["max_upload_bytes"], 2048);
    assert_eq!(health["bootstrapped"], false);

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
    let health = anon.health().await.unwrap();
    assert_eq!(health["bootstrapped"], true);

    let invite = owner
        .create_invite(&CreateInviteRequest {
            max_uses: Some(2),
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

    // 1. Avatar upload with magic-byte sniffing (application/octet-stream -> image/png)
    let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDRfake-png-payload".to_vec();
    let avatar = owner
        .upload_attachment(
            "../../evil/avatar.png",
            "application/octet-stream",
            png_bytes.clone(),
            None,
            "avatar",
        )
        .await
        .unwrap();
    assert!(avatar.channel_id.is_none());
    assert_eq!(avatar.filename, "avatar.png");
    assert_eq!(avatar.mime_type, "image/png");
    assert_eq!(avatar.size_bytes, png_bytes.len() as u64);
    assert_eq!(avatar.url, format!("/api/v1/attachments/{}", avatar.id));

    let downloaded_avatar = alice.download_attachment(avatar.id.as_str()).await.unwrap();
    assert_eq!(downloaded_avatar, png_bytes);

    // Non-image avatar upload must fail with 400
    let bad_avatar = owner
        .upload_attachment(
            "notes.txt",
            "text/plain",
            b"not an image".to_vec(),
            None,
            "avatar",
        )
        .await;
    assert!(matches!(
        bad_avatar,
        Err(ClientError::Api { status: 400, .. })
    ));

    // 2. PATCH /api/v1/auth/me updates display_name, bio, and avatar_url (and clears it)
    let updated_me = owner
        .update_my_profile(&UpdateProfileRequest {
            display_name: Some("Jesper Lugner".to_string()),
            bio: Some("Building Alting".to_string()),
            avatar_url: Some(Some(avatar.url.clone())),
        })
        .await
        .unwrap();
    assert_eq!(updated_me.display_name, "Jesper Lugner");
    assert_eq!(updated_me.bio, "Building Alting");
    assert_eq!(updated_me.avatar_url.as_deref(), Some(avatar.url.as_str()));

    let cleared_me = owner
        .update_my_profile(&UpdateProfileRequest {
            display_name: None,
            bio: None,
            avatar_url: Some(None),
        })
        .await
        .unwrap();
    assert!(cleared_me.avatar_url.is_none());
    assert_eq!(cleared_me.display_name, "Jesper Lugner");

    // 3. Bot avatar update via PATCH /api/v1/agents/{id} (and bot denied /auth/me)
    let bot_res = owner
        .create_agent(&CreateAgentRequest {
            handle: "media-bot".to_string(),
            display_name: Some("Media Bot".to_string()),
            description: Some("Handles media".to_string()),
            read_scope: AgentReadScope::AllPublic,
            invoke_policy: AgentInvokePolicy::Everyone,
            trusted_callers: None,
            scopes: None,
        })
        .await
        .unwrap();
    let bot = anon.with_token(bot_res.token);
    let bot_me_patch = bot
        .update_my_profile(&UpdateProfileRequest {
            display_name: Some("Nope".to_string()),
            ..Default::default()
        })
        .await;
    assert!(matches!(
        bot_me_patch,
        Err(ClientError::Api { status: 403, .. })
    ));

    let updated_bot = owner
        .update_agent(
            "media-bot",
            &UpdateAgentRequest {
                avatar_url: Some(Some(avatar.url.clone())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        updated_bot.principal.avatar_url.as_deref(),
        Some(avatar.url.as_str())
    );

    let cleared_bot = owner
        .update_agent(
            "media-bot",
            &UpdateAgentRequest {
                avatar_url: Some(None),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(cleared_bot.principal.avatar_url.is_none());

    // 4. Channel attachments & private channel ACL enforcement
    let secret = owner
        .create_channel(&CreateChannelRequest {
            name: "secret-media".to_string(),
            kind: ChannelKind::Private,
            topic: None,
            description: None,
        })
        .await
        .unwrap();

    let denied_upload = alice
        .upload_attachment(
            "leak.txt",
            "text/plain",
            b"secret".to_vec(),
            Some(secret.id.as_str()),
            "channel",
        )
        .await;
    assert!(matches!(
        denied_upload,
        Err(ClientError::Api { status: 403, .. })
    ));

    let secret_payload = b"top-secret-runbook-content".to_vec();
    let secret_att = owner
        .upload_attachment(
            "runbook.txt",
            "text/plain",
            secret_payload.clone(),
            Some(secret.id.as_str()),
            "channel",
        )
        .await
        .unwrap();
    assert_eq!(secret_att.channel_id, Some(secret.id.clone()));

    let denied_download = alice.download_attachment(secret_att.id.as_str()).await;
    assert!(matches!(
        denied_download,
        Err(ClientError::Api { status: 403, .. })
    ));

    owner
        .invite_member(secret.id.as_str(), &alice_reg.principal.id)
        .await
        .unwrap();
    let allowed_download = alice
        .download_attachment(secret_att.id.as_str())
        .await
        .unwrap();
    assert_eq!(allowed_download, secret_payload);

    // Check download response headers directly
    let http = reqwest::Client::new();
    let raw_resp = http
        .get(format!("{base_url}{}", secret_att.url))
        .bearer_auth(&boot.token)
        .send()
        .await
        .unwrap();
    assert_eq!(raw_resp.status(), StatusCode::OK);
    assert_eq!(
        raw_resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(
        raw_resp.headers().get("content-disposition").unwrap(),
        "attachment; filename=\"runbook.txt\""
    );

    // 5. Payload too large (413)
    let too_big = vec![0x41u8; 2049];
    let limit_err = owner
        .upload_attachment(
            "big.bin",
            "application/octet-stream",
            too_big,
            Some("general"),
            "channel",
        )
        .await;
    assert!(matches!(
        limit_err,
        Err(ClientError::Api { status: 413, .. })
    ));

    // 6. Attachment-only message (empty body + AttachmentRef block)
    let general_att = owner
        .upload_attachment(
            "screenshot.png",
            "image/png",
            png_bytes.clone(),
            Some("general"),
            "channel",
        )
        .await
        .unwrap();
    let att_only_msg = owner
        .send_message(
            "general",
            &SendMessageRequest {
                body: "".to_string(),
                thread_root_id: None,
                client_nonce: None,
                blocks: vec![MessageBlock::AttachmentRef {
                    attachment_id: general_att.id.clone(),
                    filename: general_att.filename.clone(),
                    mime_type: general_att.mime_type.clone(),
                    size_bytes: general_att.size_bytes,
                }],
            },
        )
        .await
        .unwrap();
    assert_eq!(att_only_msg.body, "");
    assert_eq!(att_only_msg.blocks.len(), 1);

    let listed = alice
        .list_messages("general", &ListMessagesQuery::default())
        .await
        .unwrap();
    assert!(listed.messages.iter().any(|m| {
        m.id == att_only_msg.id
            && m.body.is_empty()
            && matches!(
                m.blocks.first(),
                Some(MessageBlock::AttachmentRef { attachment_id, .. }) if *attachment_id == general_att.id
            )
    }));

    // Empty body without blocks is still rejected
    let empty_msg_err = owner
        .send_message(
            "general",
            &SendMessageRequest {
                body: "   ".to_string(),
                thread_root_id: None,
                client_nonce: None,
                blocks: vec![],
            },
        )
        .await;
    assert!(matches!(
        empty_msg_err,
        Err(ClientError::Api { status: 400, .. })
    ));
}

#[tokio::test]
async fn s3_sigv4_blob_store_roundtrip_and_server_integration() {
    let mock_state = MockS3State::default();
    let mock_app = Router::new()
        .route("/{*rest}", any(mock_s3_handler))
        .with_state(mock_state.clone());
    let s3_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let s3_addr = s3_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(s3_listener, mock_app).await.unwrap();
    });

    let endpoint = format!("http://{s3_addr}");
    let store = Arc::new(
        BlobStore::s3(
            S3Config {
                bucket: "alting-test".to_string(),
                region: "us-east-1".to_string(),
                endpoint: Some(endpoint),
                access_key: "test-access-key".to_string(),
                secret_key: "test-secret-key".to_string(),
                prefix: "alting/".to_string(),
                path_style: true,
            },
            reqwest::Client::new(),
        )
        .unwrap(),
    );
    assert_eq!(store.backend_kind(), StorageBackendKind::S3);

    // Direct BlobStore put / get / delete roundtrip
    let payload = b"hello-s3-sigv4-world".to_vec();
    store
        .put_object("channels/chn_test/att_test", &payload, "text/plain")
        .await
        .unwrap();
    let fetched = store.get_object("channels/chn_test/att_test").await.unwrap();
    assert_eq!(fetched, payload);

    store
        .delete_object("channels/chn_test/att_test")
        .await
        .unwrap();
    assert!(store.get_object("channels/chn_test/att_test").await.is_err());

    // Verify SigV4 headers recorded on PUT, GET, DELETE
    {
        let reqs = mock_state.requests.lock().await;
        assert!(reqs.len() >= 3);
        let put_req = &reqs[0];
        assert_eq!(put_req.method, "PUT");
        assert_eq!(put_req.path, "/alting-test/alting/channels/chn_test/att_test");
        assert_eq!(put_req.content_type.as_deref(), Some("text/plain"));
        assert_eq!(put_req.host.as_deref(), Some(s3_addr.to_string().as_str()));

        let auth = put_req.authorization.as_deref().unwrap();
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=test-access-key/"));
        assert!(auth.contains("/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature="));

        let amz_date = put_req.amz_date.as_deref().unwrap();
        assert_eq!(amz_date.len(), 16);
        assert!(amz_date.ends_with('Z'));

        let sha = put_req.content_sha256.as_deref().unwrap();
        assert_eq!(sha.len(), 64);

        let get_req = &reqs[1];
        assert_eq!(get_req.method, "GET");
        assert_eq!(
            get_req.content_sha256.as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
    }

    // Full server upload + download backed by S3 BlobStore
    let (base_url, _dir) = spawn_server_with_storage(store, 50 * 1024 * 1024).await;
    let anon = AltingClient::new(&base_url, None).unwrap();
    let health = anon.health().await.unwrap();
    assert_eq!(health["storage_backend"], "s3");
    assert_eq!(health["bootstrapped"], false);

    let boot = anon
        .bootstrap_owner(&BootstrapOwnerRequest {
            username: "jesper".to_string(),
            password: "correct-horse-battery".to_string(),
            display_name: None,
            email: None,
        })
        .await
        .unwrap();
    let owner = anon.with_token(boot.token.clone());
    let health = anon.health().await.unwrap();
    assert_eq!(health["bootstrapped"], true);

    let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDRs3-avatar".to_vec();
    let att = owner
        .upload_attachment("avatar.png", "image/png", png_bytes.clone(), None, "avatar")
        .await
        .unwrap();
    let downloaded = owner.download_attachment(att.id.as_str()).await.unwrap();
    assert_eq!(downloaded, png_bytes);
}

#[tokio::test]
async fn release_manifest_download_and_traversal_guard() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("test.db");
    let releases_dir = dir.path().join("releases");
    std::fs::create_dir_all(&releases_dir).unwrap();
    let uploads_dir = dir.path().join("uploads");
    let pool = init_db(db_path.to_str().unwrap()).await.unwrap();
    let storage = Arc::new(BlobStore::local(&uploads_dir));
    let state = AppState::with_storage_and_releases(
        pool,
        storage,
        50 * 1024 * 1024,
        releases_dir.clone(),
    );
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base_url = format!("http://{addr}");
    let http = reqwest::Client::new();

    // 1. Missing manifest -> 404
    let missing_resp = http
        .get(format!("{base_url}/api/v1/releases/latest"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    // 2. Publish manifest + zip/dmg artifacts
    let zip_bytes = b"PK\x03\x04alting-fake-zip-archive".to_vec();
    let dmg_bytes = b"koly-alting-fake-dmg-image".to_vec();
    std::fs::write(releases_dir.join("Alting-0.1.0-macos.zip"), &zip_bytes).unwrap();
    std::fs::write(releases_dir.join("Alting-0.1.0.dmg"), &dmg_bytes).unwrap();
    std::fs::write(
        releases_dir.join("latest.json"),
        r#"{
  "version": "0.1.0",
  "notes": "Alting macOS Desktop Client (0.1.0)",
  "pub_date": 1764933300000,
  "sha256": "deadbeef",
  "zip_filename": "Alting-0.1.0-macos.zip",
  "dmg_filename": "Alting-0.1.0.dmg",
  "zip_url": "/api/v1/releases/download/Alting-0.1.0-macos.zip",
  "dmg_url": "/api/v1/releases/download/Alting-0.1.0.dmg"
}"#,
    )
    .unwrap();

    // Public GET /api/v1/releases/latest succeeds without auth
    let latest_resp = http
        .get(format!("{base_url}/api/v1/releases/latest"))
        .send()
        .await
        .unwrap();
    assert_eq!(latest_resp.status(), StatusCode::OK);
    let manifest: ReleaseManifestView = latest_resp.json().await.unwrap();
    assert_eq!(manifest.version, "0.1.0");
    assert_eq!(manifest.sha256, "deadbeef");
    assert_eq!(
        manifest.zip_url,
        "/api/v1/releases/download/Alting-0.1.0-macos.zip"
    );
    assert_eq!(
        manifest.dmg_url.as_deref(),
        Some("/api/v1/releases/download/Alting-0.1.0.dmg")
    );

    // 3. Download .zip and .dmg artifacts with expected headers
    let zip_resp = http
        .get(format!("{base_url}{}", manifest.zip_url))
        .send()
        .await
        .unwrap();
    assert_eq!(zip_resp.status(), StatusCode::OK);
    assert_eq!(
        zip_resp.headers().get("content-type").unwrap(),
        "application/zip"
    );
    assert_eq!(
        zip_resp.headers().get("content-disposition").unwrap(),
        "attachment; filename=\"Alting-0.1.0-macos.zip\""
    );
    assert_eq!(
        zip_resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(zip_resp.bytes().await.unwrap().as_ref(), zip_bytes.as_slice());

    let dmg_resp = http
        .get(format!("{base_url}{}", manifest.dmg_url.unwrap()))
        .send()
        .await
        .unwrap();
    assert_eq!(dmg_resp.status(), StatusCode::OK);
    assert_eq!(
        dmg_resp.headers().get("content-type").unwrap(),
        "application/x-apple-diskimage"
    );
    assert_eq!(
        dmg_resp.headers().get("content-disposition").unwrap(),
        "attachment; filename=\"Alting-0.1.0.dmg\""
    );
    assert_eq!(
        dmg_resp.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    assert_eq!(dmg_resp.bytes().await.unwrap().as_ref(), dmg_bytes.as_slice());

    // 4. Missing valid artifact -> 404
    let not_found_resp = http
        .get(format!("{base_url}/api/v1/releases/download/Alting-9.9.9.zip"))
        .send()
        .await
        .unwrap();
    assert_eq!(not_found_resp.status(), StatusCode::NOT_FOUND);

    // 5. Traversal & invalid extension guards -> 400
    for bad_name in [
        "latest.json",
        "evil.exe",
        "..%2Fsecret.zip",
        "foo..bar.zip",
        "sub%5Cfile.dmg",
        "bad%20name.zip",
    ] {
        let bad_resp = http
            .get(format!("{base_url}/api/v1/releases/download/{bad_name}"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            bad_resp.status(),
            StatusCode::BAD_REQUEST,
            "expected 400 for {bad_name}"
        );
    }
}
