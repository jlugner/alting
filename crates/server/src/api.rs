use crate::auth::{hash_password, issue_token, verify_password, AuthPrincipal};
use crate::db::{
    agent_config_view_from_row, append_event, can_access_channel, channel_view_from_row,
    load_principal_view, now_millis,
};
use crate::error::AppError;
use crate::service;
use crate::storage::sha256_hex;
use crate::AppState;
use alting_protocol::{
    AckEventsRequest, AckEventsResponse, AgentConfigView, AttachmentId, AttachmentView,
    AuthResponse, BootstrapOwnerRequest, ChannelId, ChannelView, CreateAgentRequest,
    CreateAgentResponse, CreateChannelRequest, CreateInviteRequest, CreateInviteResponse,
    CreatePromptRequest, InteractivePromptView, InviteView, ListAgentsResponse,
    ListChannelsResponse, ListMessagesQuery, ListMessagesResponse, ListPinsResponse,
    ListPrincipalsResponse, LoginRequest, MarkReadResponse, MessageId, MessageView,
    OpenDmRequest, PrincipalId, PrincipalKind, PrincipalView, PromptId, ReactionRequest,
    RegisterRequest, ReleaseManifestView,
    ResolvePromptRequest, SearchQuery, SearchResponse, SendMessageRequest, SetActivityRequest,
    ThreadResponse, TokenScope, UpdateAgentRequest, UpdateMessageRequest, UpdateProfileRequest,
    WaitEventsQuery, WaitEventsResponse,
};
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, ETAG,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde_json::json;
use sqlx::Row;

fn member_joined_payload(
    channel_id: &ChannelId,
    principal_id: &PrincipalId,
    channel: &ChannelView,
) -> serde_json::Value {
    json!({
        "channel_id": channel_id,
        "principal_id": principal_id,
        "channel": channel,
    })
}

async fn load_channel_view_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    channel_id: &ChannelId,
) -> Result<ChannelView, AppError> {
    let row = sqlx::query(
        "SELECT id, kind, name, topic, description, is_archived, created_by, created_at,
                1 AS is_member, 0 AS last_read_seq, 0 AS unread_count
         FROM channels
         WHERE id = ?",
    )
    .bind(channel_id.as_str())
    .fetch_one(&mut **tx)
    .await?;
    channel_view_from_row(&row)
}

fn normalize_handle(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim().trim_start_matches('@').to_ascii_lowercase();
    if trimmed.is_empty() || trimmed.len() > 32 {
        return Err(AppError::BadRequest(
            "handle must be 1..=32 characters".to_string(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(AppError::BadRequest(
            "handle may only contain lowercase letters, digits, '-' and '_'".to_string(),
        ));
    }
    Ok(trimmed)
}

async fn resolve_channel_id(
    state: &AppState,
    channel_ref: &str,
) -> Result<ChannelId, AppError> {
    service::resolve_channel_id(state, channel_ref).await
}

async fn workspace_bootstrapped(pool: &sqlx::SqlitePool) -> Result<bool, AppError> {
    let row = sqlx::query("SELECT EXISTS(SELECT 1 FROM human_accounts) AS bootstrapped")
        .fetch_one(pool)
        .await?;
    let bootstrapped: i64 = row.try_get("bootstrapped")?;
    Ok(bootstrapped != 0)
}

pub async fn health(State(state): State<AppState>) -> Result<Json<serde_json::Value>, AppError> {
    let bootstrapped = workspace_bootstrapped(&state.pool).await?;
    Ok(Json(json!({
        "status": "ok",
        "service": "alting-server",
        "storage_backend": state.storage.backend_kind().as_str(),
        "max_upload_bytes": state.max_upload_bytes,
        "bootstrapped": bootstrapped,
    })))
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub async fn join_invite_page(
    Path(code): Path<String>,
) -> (StatusCode, [(HeaderName, HeaderValue); 1], String) {
    let safe_code = escape_html(code.trim());
    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Join Alting</title>
<style>
  :root {{ color-scheme: light dark; --bg: #0f1115; --card: #161920; --fg: #e7eaf0; --muted: #8a93a6; --border: #262b36; --accent: #5eead4; }}
  @media (prefers-color-scheme: light) {{ :root {{ --bg: #f6f7f9; --card: #ffffff; --fg: #111827; --muted: #6b7280; --border: #e5e7eb; --accent: #0f766e; }} }}
  * {{ box-sizing: border-box; }}
  body {{ margin: 0; min-height: 100vh; display: grid; place-items: center; padding: 24px; background: var(--bg); color: var(--fg); font: 15px/1.5 -apple-system, BlinkMacSystemFont, "Inter", "Segoe UI", sans-serif; }}
  main {{ width: min(620px, 100%); background: var(--card); border: 1px solid var(--border); border-radius: 14px; padding: 28px; }}
  h1 {{ margin: 0 0 6px; font-size: 20px; font-weight: 600; }}
  p {{ margin: 0 0 18px; color: var(--muted); }}
  h2 {{ margin: 18px 0 8px; font-size: 13px; text-transform: uppercase; letter-spacing: .06em; color: var(--muted); }}
  pre {{ margin: 0; padding: 12px 14px; background: var(--bg); border: 1px solid var(--border); border-radius: 9px; overflow-x: auto; font: 13px/1.45 ui-monospace, SFMono-Regular, Menlo, monospace; }}
  code {{ color: var(--accent); }}
  .code-pill {{ display: inline-block; padding: 2px 8px; border-radius: 6px; border: 1px solid var(--border); background: var(--bg); font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 13px; }}
</style>
</head>
<body>
<main>
  <h1>You're invited to Alting</h1>
  <p>Invite code: <span class="code-pill">{safe_code}</span></p>
  <h2>Join in Terminal (Linux / Omarchy / macOS)</h2>
  <pre><code id="cmd-join">alting join &lt;this-url&gt;</code></pre>
  <h2>Need to install Alting first?</h2>
  <pre><code>curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install.sh | bash</code></pre>
  <h2>macOS Desktop App</h2>
  <pre><code>curl -fsSL https://raw.githubusercontent.com/jlugner/alting/main/scripts/install-mac.sh | bash</code></pre>
</main>
<script>
  document.getElementById("cmd-join").textContent = "alting join " + window.location.href;
</script>
</body>
</html>"#
    );
    (
        StatusCode::OK,
        [(CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))],
        html,
    )
}

pub async fn bootstrap_owner(
    State(state): State<AppState>,
    Json(req): Json<BootstrapOwnerRequest>,
) -> Result<Json<AuthResponse>, AppError> {
    let username = normalize_handle(&req.username)?;
    let display_name = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&username)
        .to_string();
    let email = req
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let password_hash = hash_password(&req.password)?;

    let mut tx = state.pool.begin().await?;

    let count_row = sqlx::query("SELECT COUNT(*) AS cnt FROM human_accounts")
        .fetch_one(&mut *tx)
        .await?;
    let human_count: i64 = count_row.try_get("cnt")?;
    if human_count > 0 {
        return Err(AppError::Conflict(
            "workspace already bootstrapped; register with an invite code".to_string(),
        ));
    }

    let now = now_millis();
    let owner_id = PrincipalId::new_human();
    let general_id = ChannelId::new();
    let scopes = TokenScope::default_human_scopes();

    sqlx::query(
        "INSERT INTO principals (id, kind, handle, display_name, created_at)
         VALUES (?, 'human', ?, ?, ?)",
    )
    .bind(owner_id.as_str())
    .bind(&username)
    .bind(&display_name)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO human_accounts (principal_id, email, password_hash, workspace_role, created_at)
         VALUES (?, ?, ?, 'owner', ?)",
    )
    .bind(owner_id.as_str())
    .bind(email.as_deref())
    .bind(&password_hash)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO channels (id, kind, name, topic, description, created_by, created_at)
         VALUES (?, 'public', 'general', 'Workspace assembly', 'Default public channel for Alting.', ?, ?)",
    )
    .bind(general_id.as_str())
    .bind(owner_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO channel_members (channel_id, principal_id, role, joined_at)
         VALUES (?, ?, 'owner', ?)",
    )
    .bind(general_id.as_str())
    .bind(owner_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let token = issue_token(&mut *tx, &owner_id, "bootstrap", &scopes).await?;
    let principal = load_principal_view(&mut *tx, &owner_id).await?;

    let ch_event = append_event(
        &mut tx,
        "channel.created",
        Some(&general_id),
        None,
        &owner_id,
        json!({ "channel_id": general_id, "name": "general", "kind": "public" }),
        now,
    )
    .await?;

    tx.commit().await?;
    state.hub.publish_event(ch_event);

    Ok(Json(AuthResponse {
        principal,
        token,
        scopes,
    }))
}

pub async fn create_invite(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Json(req): Json<CreateInviteRequest>,
) -> Result<Json<CreateInviteResponse>, AppError> {
    if auth.kind != PrincipalKind::Human {
        return Err(AppError::Forbidden(
            "only human accounts can create workspace invites".to_string(),
        ));
    }

    let mut bytes = [0u8; 9];
    rand::thread_rng().fill_bytes(&mut bytes);
    let code = format!("alt_inv_{}", URL_SAFE_NO_PAD.encode(bytes));
    let now = now_millis();
    let expires_at = req
        .expires_in_hours
        .map(|h| now + h.saturating_mul(3_600_000));

    sqlx::query(
        "INSERT INTO server_invites (code, created_by, max_uses, uses_count, expires_at, created_at)
         VALUES (?, ?, ?, 0, ?, ?)",
    )
    .bind(&code)
    .bind(auth.principal_id.as_str())
    .bind(req.max_uses)
    .bind(expires_at)
    .bind(now)
    .execute(&state.pool)
    .await?;

    Ok(Json(CreateInviteResponse {
        invite: InviteView {
            code,
            created_by: auth.principal_id,
            max_uses: req.max_uses,
            uses_count: 0,
            expires_at,
            created_at: now,
        },
    }))
}

pub async fn register(
    State(state): State<AppState>,
    Json(req): Json<RegisterRequest>,
) -> Result<Json<AuthResponse>, AppError> {
    let username = normalize_handle(&req.username)?;
    let display_name = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&username)
        .to_string();
    let email = req
        .email
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let password_hash = hash_password(&req.password)?;

    let mut tx = state.pool.begin().await?;
    let now = now_millis();

    let invite_row = sqlx::query(
        "SELECT code, max_uses, uses_count, expires_at
         FROM server_invites
         WHERE code = ?",
    )
    .bind(req.invite_code.trim())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::Unauthorized("invalid invite code".to_string()))?;

    let expires_at: Option<i64> = invite_row.try_get("expires_at")?;
    if let Some(exp) = expires_at {
        if exp <= now {
            return Err(AppError::Unauthorized("invite code has expired".to_string()));
        }
    }

    let max_uses: Option<i64> = invite_row.try_get("max_uses")?;
    let uses_count: i64 = invite_row.try_get("uses_count")?;
    if let Some(max) = max_uses {
        if uses_count >= max {
            return Err(AppError::Unauthorized(
                "invite code has reached maximum uses".to_string(),
            ));
        }
    }

    let existing_handle = sqlx::query("SELECT 1 FROM principals WHERE handle = ?")
        .bind(&username)
        .fetch_optional(&mut *tx)
        .await?;
    if existing_handle.is_some() {
        return Err(AppError::Conflict(format!(
            "username '{username}' is already taken"
        )));
    }

    let user_id = PrincipalId::new_human();
    let scopes = TokenScope::default_human_scopes();

    sqlx::query(
        "INSERT INTO principals (id, kind, handle, display_name, created_at)
         VALUES (?, 'human', ?, ?, ?)",
    )
    .bind(user_id.as_str())
    .bind(&username)
    .bind(&display_name)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO human_accounts (principal_id, email, password_hash, workspace_role, created_at)
         VALUES (?, ?, ?, 'member', ?)",
    )
    .bind(user_id.as_str())
    .bind(email.as_deref())
    .bind(&password_hash)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query("UPDATE server_invites SET uses_count = uses_count + 1 WHERE code = ?")
        .bind(req.invite_code.trim())
        .execute(&mut *tx)
        .await?;

    if let Some(general_row) =
        sqlx::query("SELECT id FROM channels WHERE name = 'general' AND kind = 'public'")
            .fetch_optional(&mut *tx)
            .await?
    {
        let general_id: String = general_row.try_get("id")?;
        sqlx::query(
            "INSERT OR IGNORE INTO channel_members (channel_id, principal_id, role, joined_at)
             VALUES (?, ?, 'member', ?)",
        )
        .bind(&general_id)
        .bind(user_id.as_str())
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }

    let token = issue_token(&mut *tx, &user_id, "register", &scopes).await?;
    let principal = load_principal_view(&mut *tx, &user_id).await?;
    let principal_event = append_event(
        &mut tx,
        "principal.created",
        None,
        None,
        &user_id,
        serde_json::to_value(&principal).map_err(|e| {
            AppError::Internal(format!("serialize principal event: {e}"))
        })?,
        now,
    )
    .await?;
    tx.commit().await?;
    state.hub.publish_event(principal_event);

    Ok(Json(AuthResponse {
        principal,
        token,
        scopes,
    }))
}

pub async fn login(
    State(state): State<AppState>,
    Json(req): Json<LoginRequest>,
) -> Result<Json<AuthResponse>, AppError> {
    let username = normalize_handle(&req.username)?;

    let row = sqlx::query(
        "SELECT p.id, ha.password_hash
         FROM principals p
         JOIN human_accounts ha ON ha.principal_id = p.id
         WHERE p.handle = ? AND p.kind = 'human'",
    )
    .bind(&username)
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        let message = if workspace_bootstrapped(&state.pool).await? {
            "invalid username or password"
        } else {
            "This server has no owner yet."
        };
        return Err(AppError::Unauthorized(message.to_string()));
    };

    let principal_id_str: String = row.try_get("id")?;
    let password_hash: String = row.try_get("password_hash")?;
    if !verify_password(&req.password, &password_hash)? {
        return Err(AppError::Unauthorized(
            "invalid username or password".to_string(),
        ));
    }

    let principal_id: PrincipalId = principal_id_str
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid principal id in db: {e}")))?;
    let scopes = TokenScope::default_human_scopes();
    let token_name = req.token_name.as_deref().unwrap_or("cli-login");
    let token = issue_token(&state.pool, &principal_id, token_name, &scopes).await?;
    let principal = load_principal_view(&state.pool, &principal_id).await?;

    Ok(Json(AuthResponse {
        principal,
        token,
        scopes,
    }))
}

pub async fn me(
    State(state): State<AppState>,
    auth: AuthPrincipal,
) -> Result<Json<serde_json::Value>, AppError> {
    let principal = load_principal_view(&state.pool, &auth.principal_id).await?;
    Ok(Json(json!({
        "principal": principal,
        "scopes": auth.scopes,
    })))
}

pub async fn update_me(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Json(req): Json<UpdateProfileRequest>,
) -> Result<Json<PrincipalView>, AppError> {
    if auth.kind != PrincipalKind::Human {
        return Err(AppError::Forbidden(
            "only human accounts can update their profile".to_string(),
        ));
    }

    let existing = load_principal_view(&state.pool, &auth.principal_id).await?;

    let display_name = match req.display_name {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(AppError::BadRequest(
                    "display_name must not be empty".to_string(),
                ));
            }
            trimmed.to_string()
        }
        None => existing.display_name,
    };

    let bio = req.bio.unwrap_or(existing.bio);

    let avatar_url = match req.avatar_url {
        Some(opt) => opt
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty()),
        None => existing.avatar_url,
    };

    sqlx::query(
        "UPDATE principals SET display_name = ?, bio = ?, avatar_url = ? WHERE id = ?",
    )
    .bind(&display_name)
    .bind(&bio)
    .bind(avatar_url.as_deref())
    .bind(auth.principal_id.as_str())
    .execute(&state.pool)
    .await?;

    let updated = load_principal_view(&state.pool, &auth.principal_id).await?;
    Ok(Json(updated))
}

#[derive(Debug, serde::Deserialize)]
pub struct UploadAttachmentQuery {
    pub filename: Option<String>,
    pub channel_id: Option<String>,
    pub purpose: Option<String>,
}

const MAX_AVATAR_BYTES: usize = 10 * 1024 * 1024;

fn sanitize_filename(raw: Option<&str>) -> String {
    let base = raw
        .unwrap_or("")
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| !c.is_control() && *c != '"')
        .collect::<String>();
    let trimmed = base.trim();
    if trimmed.is_empty() {
        "attachment.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

fn sniff_mime_type(header_ct: Option<&str>, filename: &str, body: &[u8]) -> String {
    if let Some(raw) = header_ct {
        let base = raw.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        if !base.is_empty() && base != "application/octet-stream" {
            return base;
        }
    }

    if body.starts_with(b"\x89PNG\r\n\x1a\n") {
        return "image/png".to_string();
    }
    if body.starts_with(b"\xFF\xD8\xFF") {
        return "image/jpeg".to_string();
    }
    if body.starts_with(b"GIF87a") || body.starts_with(b"GIF89a") {
        return "image/gif".to_string();
    }
    if body.len() >= 12 && &body[0..4] == b"RIFF" && &body[8..12] == b"WEBP" {
        return "image/webp".to_string();
    }
    if body.starts_with(b"%PDF-") {
        return "application/pdf".to_string();
    }

    let ext = filename
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "rs" => "text/x-rust",
        "swift" => "text/x-swift",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
    .to_string()
}

pub async fn upload_attachment(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Query(query): Query<UploadAttachmentQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<AttachmentView>, AppError> {
    auth.require_scope(TokenScope::FilesWrite)?;

    let purpose = query.purpose.as_deref().unwrap_or("channel");
    if purpose != "channel" && purpose != "avatar" {
        return Err(AppError::BadRequest(format!(
            "unsupported attachment purpose '{purpose}': expected 'channel' or 'avatar'"
        )));
    }

    let channel_id = if purpose == "channel" {
        let channel_ref = query
            .channel_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::BadRequest("channel_id is required for channel attachments".to_string())
            })?;
        let cid = resolve_channel_id(&state, channel_ref).await?;
        if !can_access_channel(&state.pool, &auth, &cid).await? {
            return Err(AppError::Forbidden(format!(
                "no access to channel {channel_ref}"
            )));
        }
        Some(cid)
    } else {
        None
    };

    if body.is_empty() {
        return Err(AppError::BadRequest(
            "attachment body must not be empty".to_string(),
        ));
    }

    if body.len() > state.max_upload_bytes {
        return Err(AppError::PayloadTooLarge(format!(
            "attachment exceeds maximum upload size of {} bytes",
            state.max_upload_bytes
        )));
    }

    let filename = sanitize_filename(query.filename.as_deref());
    let header_ct = headers.get(CONTENT_TYPE).and_then(|v| v.to_str().ok());
    let mime_type = sniff_mime_type(header_ct, &filename, &body);

    if purpose == "avatar" {
        if !mime_type.starts_with("image/") {
            return Err(AppError::BadRequest(format!(
                "avatar uploads must be an image/* mime type, got '{mime_type}'"
            )));
        }
        let avatar_limit = state.max_upload_bytes.min(MAX_AVATAR_BYTES);
        if body.len() > avatar_limit {
            return Err(AppError::PayloadTooLarge(format!(
                "avatar exceeds maximum upload size of {avatar_limit} bytes"
            )));
        }
    }

    let sha256 = sha256_hex(&body);
    let id = AttachmentId::new();
    let storage_key = match &channel_id {
        Some(cid) => format!("channels/{cid}/{id}"),
        None => format!("avatars/{id}"),
    };
    let size_bytes = body.len() as u64;
    let now = now_millis();

    state
        .storage
        .put_object(&storage_key, &body, &mime_type)
        .await?;

    if let Err(err) = sqlx::query(
        "INSERT INTO attachments (id, channel_id, message_id, uploader_id, filename, mime_type, size_bytes, sha256, storage_key, purpose, created_at)
         VALUES (?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(id.as_str())
    .bind(channel_id.as_ref().map(ChannelId::as_str))
    .bind(auth.principal_id.as_str())
    .bind(&filename)
    .bind(&mime_type)
    .bind(size_bytes as i64)
    .bind(&sha256)
    .bind(&storage_key)
    .bind(purpose)
    .bind(now)
    .execute(&state.pool)
    .await
    {
        let _ = state.storage.delete_object(&storage_key).await;
        return Err(err.into());
    }

    Ok(Json(AttachmentView {
        url: format!("/api/v1/attachments/{id}"),
        id,
        channel_id,
        uploader_id: auth.principal_id,
        filename,
        mime_type,
        size_bytes,
        sha256,
        created_at: now,
    }))
}

pub async fn download_attachment(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(id): Path<AttachmentId>,
) -> Result<(StatusCode, HeaderMap, Vec<u8>), AppError> {
    auth.require_scope(TokenScope::FilesRead)?;

    let row = sqlx::query(
        "SELECT channel_id, filename, mime_type, sha256, storage_key, purpose
         FROM attachments WHERE id = ?",
    )
    .bind(id.as_str())
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("attachment not found: {id}")))?;

    let purpose: String = row.try_get("purpose")?;
    let channel_id_opt: Option<String> = row.try_get("channel_id")?;
    if purpose == "channel" {
        let ch_str = channel_id_opt.ok_or_else(|| {
            AppError::Internal(format!("channel attachment {id} missing channel_id"))
        })?;
        let channel_id: ChannelId = ch_str
            .parse()
            .map_err(|e| AppError::Internal(format!("invalid channel_id on attachment: {e}")))?;
        if !can_access_channel(&state.pool, &auth, &channel_id).await? {
            return Err(AppError::Forbidden(format!(
                "no access to attachment channel {channel_id}"
            )));
        }
    }

    let filename: String = row.try_get("filename")?;
    let mime_type: String = row.try_get("mime_type")?;
    let sha256: String = row.try_get("sha256")?;
    let storage_key: String = row.try_get("storage_key")?;

    let bytes = state.storage.get_object(&storage_key).await?;

    let mut headers = HeaderMap::new();
    let ct_val = HeaderValue::from_str(&mime_type)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    headers.insert(CONTENT_TYPE, ct_val);
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(etag_val) = HeaderValue::from_str(&format!("\"{sha256}\"")) {
        headers.insert(ETAG, etag_val);
    }
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    let disposition = if mime_type.starts_with("image/") || mime_type == "application/pdf" {
        HeaderValue::from_static("inline")
    } else {
        let safe_name = sanitize_filename(Some(&filename));
        HeaderValue::from_str(&format!("attachment; filename=\"{safe_name}\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment"))
    };
    headers.insert(CONTENT_DISPOSITION, disposition);

    Ok((StatusCode::OK, headers, bytes))
}

pub async fn create_agent(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Json(req): Json<CreateAgentRequest>,
) -> Result<Json<CreateAgentResponse>, AppError> {
    if auth.kind != PrincipalKind::Human {
        return Err(AppError::Forbidden(
            "only human accounts can create bots".to_string(),
        ));
    }

    let handle = normalize_handle(&req.handle)?;
    let display_name = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&handle)
        .to_string();
    let description = req.description.unwrap_or_default();
    let scopes = req
        .scopes
        .unwrap_or_else(TokenScope::default_agent_scopes);

    let mut tx = state.pool.begin().await?;
    let now = now_millis();

    let existing = sqlx::query("SELECT 1 FROM principals WHERE handle = ?")
        .bind(&handle)
        .fetch_optional(&mut *tx)
        .await?;
    if existing.is_some() {
        return Err(AppError::Conflict(format!(
            "handle '@{handle}' is already taken"
        )));
    }

    let agent_id = PrincipalId::new_agent();

    sqlx::query(
        "INSERT INTO principals (id, kind, handle, display_name, bio, created_at)
         VALUES (?, 'agent', ?, ?, ?, ?)",
    )
    .bind(agent_id.as_str())
    .bind(&handle)
    .bind(&display_name)
    .bind(&description)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO agent_configs (principal_id, owner_human_id, description, read_scope, invoke_policy, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(agent_id.as_str())
    .bind(auth.principal_id.as_str())
    .bind(&description)
    .bind(req.read_scope.as_str())
    .bind(req.invoke_policy.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    if let Some(trusted_callers) = req.trusted_callers {
        for caller_id in trusted_callers {
            sqlx::query(
                "INSERT OR IGNORE INTO agent_trusted_callers (agent_principal_id, caller_principal_id, added_at)
                 VALUES (?, ?, ?)",
            )
            .bind(agent_id.as_str())
            .bind(caller_id.as_str())
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
    }

    let token = issue_token(&mut *tx, &agent_id, "bot-default", &scopes).await?;
    let row = sqlx::query(
        "SELECT
            p.id, p.kind, p.handle, p.display_name, p.avatar_url, p.bio, p.created_at,
            ac.owner_human_id, ac.description, ac.read_scope, ac.invoke_policy, ac.max_auto_turns, ac.is_active
         FROM principals p
         JOIN agent_configs ac ON ac.principal_id = p.id
         WHERE p.id = ?",
    )
    .bind(agent_id.as_str())
    .fetch_one(&mut *tx)
    .await?;

    let agent = agent_config_view_from_row(&row)?;
    let principal_event = append_event(
        &mut tx,
        "principal.created",
        None,
        None,
        &auth.principal_id,
        serde_json::to_value(&agent.principal).map_err(|e| {
            AppError::Internal(format!("serialize principal event: {e}"))
        })?,
        now,
    )
    .await?;
    let agent_event = append_event(
        &mut tx,
        "agent.created",
        None,
        None,
        &auth.principal_id,
        serde_json::to_value(&agent)
            .map_err(|e| AppError::Internal(format!("serialize agent event: {e}")))?,
        now,
    )
    .await?;
    tx.commit().await?;
    state.hub.publish_event(principal_event);
    state.hub.publish_event(agent_event);

    Ok(Json(CreateAgentResponse {
        agent,
        token,
        scopes,
    }))
}

pub async fn list_agents(
    State(state): State<AppState>,
    auth: AuthPrincipal,
) -> Result<Json<ListAgentsResponse>, AppError> {
    let agents = service::svc_list_agents(&state, &auth).await?;
    Ok(Json(ListAgentsResponse { agents }))
}

pub async fn list_principals(
    State(state): State<AppState>,
    auth: AuthPrincipal,
) -> Result<Json<ListPrincipalsResponse>, AppError> {
    let principals = service::svc_list_principals(&state, &auth).await?;
    Ok(Json(ListPrincipalsResponse { principals }))
}

pub async fn open_dm(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Json(req): Json<OpenDmRequest>,
) -> Result<Json<ChannelView>, AppError> {
    let channel = service::svc_open_dm(&state, &auth, &req.target_principal).await?;
    Ok(Json(channel))
}

pub async fn update_agent(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(agent_ref): Path<String>,
    Json(req): Json<UpdateAgentRequest>,
) -> Result<Json<AgentConfigView>, AppError> {
    let agent = service::svc_update_agent(&state, &auth, &agent_ref, req).await?;
    Ok(Json(agent))
}

pub async fn list_channels(
    State(state): State<AppState>,
    auth: AuthPrincipal,
) -> Result<Json<ListChannelsResponse>, AppError> {
    let listed = service::svc_list_channels(&state, &auth).await?;
    Ok(Json(ListChannelsResponse {
        channels: listed.channels,
        head_seq: listed.head_seq,
    }))
}

pub async fn mark_channel_read(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(channel_ref): Path<String>,
) -> Result<Json<MarkReadResponse>, AppError> {
    let marked = service::svc_mark_channel_read(&state, &auth, &channel_ref).await?;
    Ok(Json(marked))
}

pub async fn create_channel(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Json(req): Json<CreateChannelRequest>,
) -> Result<Json<ChannelView>, AppError> {
    let channel = service::svc_create_channel(&state, &auth, req).await?;
    Ok(Json(channel))
}

pub async fn join_channel(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(channel_ref): Path<String>,
) -> Result<Json<ChannelView>, AppError> {
    let channel_id = resolve_channel_id(&state, &channel_ref).await?;

    let mut tx = state.pool.begin().await?;
    let row = sqlx::query(
        "SELECT id, kind, name, topic, description, is_archived, created_by, created_at
         FROM channels WHERE id = ?",
    )
    .bind(channel_id.as_str())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::NotFound(format!("channel not found: {channel_ref}")))?;

    let kind: String = row.try_get("kind")?;
    if kind != "public" {
        return Err(AppError::Forbidden(
            "only public channels can be joined directly".to_string(),
        ));
    }

    let now = now_millis();
    sqlx::query(
        "INSERT OR IGNORE INTO channel_members (channel_id, principal_id, role, joined_at)
         VALUES (?, ?, 'member', ?)",
    )
    .bind(channel_id.as_str())
    .bind(auth.principal_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let channel = load_channel_view_tx(&mut tx, &channel_id).await?;
    let event = append_event(
        &mut tx,
        "channel.member_joined",
        Some(&channel_id),
        None,
        &auth.principal_id,
        member_joined_payload(&channel_id, &auth.principal_id, &channel),
        now,
    )
    .await?;

    tx.commit().await?;
    state.hub.publish_event(event);

    Ok(Json(channel))
}

#[derive(Debug, serde::Deserialize)]
pub struct InviteMemberRequest {
    pub principal_id: PrincipalId,
}

pub async fn invite_member_to_channel(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(channel_ref): Path<String>,
    Json(req): Json<InviteMemberRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    auth.require_scope(TokenScope::ChannelsManage)?;
    let channel_id = resolve_channel_id(&state, &channel_ref).await?;

    if !can_access_channel(&state.pool, &auth, &channel_id).await? {
        return Err(AppError::Forbidden(
            "you do not have access to this channel".to_string(),
        ));
    }

    let now = now_millis();
    let mut tx = state.pool.begin().await?;

    let target_exists = sqlx::query("SELECT 1 FROM principals WHERE id = ?")
        .bind(req.principal_id.as_str())
        .fetch_optional(&mut *tx)
        .await?;
    if target_exists.is_none() {
        return Err(AppError::NotFound(format!(
            "principal not found: {}",
            req.principal_id
        )));
    }

    sqlx::query(
        "INSERT OR IGNORE INTO channel_members (channel_id, principal_id, role, joined_at)
         VALUES (?, ?, 'member', ?)",
    )
    .bind(channel_id.as_str())
    .bind(req.principal_id.as_str())
    .bind(now)
    .execute(&mut *tx)
    .await?;

    let channel = load_channel_view_tx(&mut tx, &channel_id).await?;
    let event = append_event(
        &mut tx,
        "channel.member_joined",
        Some(&channel_id),
        None,
        &auth.principal_id,
        member_joined_payload(&channel_id, &req.principal_id, &channel),
        now,
    )
    .await?;

    tx.commit().await?;
    state.hub.publish_event(event);

    Ok(Json(json!({
        "channel_id": channel_id,
        "principal_id": req.principal_id,
        "added": true,
    })))
}

pub async fn send_message(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(channel_ref): Path<String>,
    Json(req): Json<SendMessageRequest>,
) -> Result<Json<MessageView>, AppError> {
    let msg = service::svc_send_message(&state, &auth, &channel_ref, req).await?;
    Ok(Json(msg))
}

pub async fn update_message(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(msg_id): Path<MessageId>,
    Json(req): Json<UpdateMessageRequest>,
) -> Result<Json<MessageView>, AppError> {
    let msg = service::svc_update_message(&state, &auth, &msg_id, req).await?;
    Ok(Json(msg))
}

pub async fn delete_message(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(msg_id): Path<MessageId>,
) -> Result<Json<serde_json::Value>, AppError> {
    service::svc_delete_message(&state, &auth, &msg_id).await?;
    Ok(Json(json!({ "deleted": true, "message_id": msg_id })))
}

pub async fn list_messages(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(channel_ref): Path<String>,
    Query(query): Query<ListMessagesQuery>,
) -> Result<Json<ListMessagesResponse>, AppError> {
    let res = service::svc_list_messages(&state, &auth, &channel_ref, query).await?;
    Ok(Json(res))
}

pub async fn search_messages(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Query(query): Query<SearchQuery>,
) -> Result<Json<SearchResponse>, AppError> {
    let res = service::svc_search_messages(&state, &auth, query).await?;
    Ok(Json(res))
}

pub async fn add_reaction(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(msg_id): Path<MessageId>,
    Json(req): Json<ReactionRequest>,
) -> Result<Json<MessageView>, AppError> {
    let msg = service::svc_add_reaction(&state, &auth, &msg_id, &req.emoji).await?;
    Ok(Json(msg))
}

pub async fn remove_reaction(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path((msg_id, emoji)): Path<(MessageId, String)>,
) -> Result<Json<MessageView>, AppError> {
    let msg = service::svc_remove_reaction(&state, &auth, &msg_id, &emoji).await?;
    Ok(Json(msg))
}

pub async fn list_pins(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(channel_ref): Path<String>,
) -> Result<Json<ListPinsResponse>, AppError> {
    let res = service::svc_list_pins(&state, &auth, &channel_ref).await?;
    Ok(Json(res))
}

pub async fn pin_message(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path((_channel_ref, msg_id)): Path<(String, MessageId)>,
) -> Result<Json<serde_json::Value>, AppError> {
    service::svc_pin_message(&state, &auth, &msg_id).await?;
    Ok(Json(json!({ "pinned": true })))
}

pub async fn unpin_message(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path((_channel_ref, msg_id)): Path<(String, MessageId)>,
) -> Result<Json<serde_json::Value>, AppError> {
    service::svc_unpin_message(&state, &auth, &msg_id).await?;
    Ok(Json(json!({ "pinned": false })))
}

pub async fn create_prompt(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Json(req): Json<CreatePromptRequest>,
) -> Result<Json<InteractivePromptView>, AppError> {
    let prompt = service::svc_create_prompt(&state, &auth, req).await?;
    Ok(Json(prompt))
}

pub async fn get_prompt(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(prompt_id): Path<PromptId>,
) -> Result<Json<InteractivePromptView>, AppError> {
    let prompt = service::svc_get_prompt(&state, &auth, &prompt_id).await?;
    Ok(Json(prompt))
}

pub async fn resolve_prompt(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(prompt_id): Path<PromptId>,
    Json(req): Json<ResolvePromptRequest>,
) -> Result<Json<InteractivePromptView>, AppError> {
    let prompt = service::svc_resolve_prompt(&state, &auth, &prompt_id, req).await?;
    Ok(Json(prompt))
}

pub async fn wait_events(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Query(query): Query<WaitEventsQuery>,
) -> Result<Json<WaitEventsResponse>, AppError> {
    let res = service::svc_wait_events(&state, &auth, query).await?;
    Ok(Json(res))
}

pub async fn ack_events(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Json(req): Json<AckEventsRequest>,
) -> Result<Json<AckEventsResponse>, AppError> {
    let res = service::svc_ack_events(&state, &auth, req).await?;
    Ok(Json(res))
}

#[derive(Debug, serde::Deserialize)]
pub struct ThreadQuery {
    pub limit: Option<u32>,
}

pub async fn get_thread(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(root_id): Path<MessageId>,
    Query(query): Query<ThreadQuery>,
) -> Result<Json<ThreadResponse>, AppError> {
    let (root_message, replies) =
        service::svc_read_thread(&state, &auth, &root_id, query.limit).await?;
    Ok(Json(ThreadResponse {
        root_message,
        replies,
    }))
}

pub async fn pin_message_by_id(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(msg_id): Path<MessageId>,
) -> Result<Json<serde_json::Value>, AppError> {
    service::svc_pin_message(&state, &auth, &msg_id).await?;
    Ok(Json(json!({ "pinned": true })))
}

pub async fn unpin_message_by_id(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(msg_id): Path<MessageId>,
) -> Result<Json<serde_json::Value>, AppError> {
    service::svc_unpin_message(&state, &auth, &msg_id).await?;
    Ok(Json(json!({ "pinned": false })))
}

pub async fn set_channel_activity(
    State(state): State<AppState>,
    auth: AuthPrincipal,
    Path(channel_ref): Path<String>,
    Json(req): Json<SetActivityRequest>,
) -> Result<Json<serde_json::Value>, AppError> {
    auth.require_scope(TokenScope::MessagesWrite)?;
    let channel_id = resolve_channel_id(&state, &channel_ref).await?;
    if !can_access_channel(&state.pool, &auth, &channel_id).await? {
        return Err(AppError::Forbidden(format!(
            "no access to channel {channel_ref}"
        )));
    }
    state.hub.publish_activity(
        auth.principal_id,
        channel_id,
        req.thread_root_id,
        req.status,
    );
    Ok(Json(json!({ "ok": true })))
}

fn validate_release_filename(filename: &str) -> Result<&'static str, AppError> {
    if filename.is_empty()
        || filename.contains("..")
        || filename.contains('/')
        || filename.contains('\\')
        || !filename
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        return Err(AppError::BadRequest("invalid release filename".to_string()));
    }

    if filename.ends_with(".zip") {
        Ok("application/zip")
    } else if filename.ends_with(".dmg") {
        Ok("application/x-apple-diskimage")
    } else {
        Err(AppError::BadRequest(
            "release artifact must end with .zip or .dmg".to_string(),
        ))
    }
}

pub async fn latest_release(
    State(state): State<AppState>,
) -> Result<Json<ReleaseManifestView>, AppError> {
    let manifest_path = state.releases_dir.join("latest.json");
    let bytes = match tokio::fs::read(&manifest_path).await {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::NotFound(
                "no release manifest published".to_string(),
            ));
        }
        Err(err) => {
            return Err(AppError::Internal(format!(
                "failed to read release manifest: {err}"
            )));
        }
    };

    let manifest: ReleaseManifestView = serde_json::from_slice(&bytes)
        .map_err(|err| AppError::Internal(format!("invalid release manifest JSON: {err}")))?;
    Ok(Json(manifest))
}

pub async fn download_release(
    State(state): State<AppState>,
    Path(filename): Path<String>,
) -> Result<(StatusCode, HeaderMap, Vec<u8>), AppError> {
    let content_type = validate_release_filename(&filename)?;
    let artifact_path = state.releases_dir.join(&filename);
    let bytes = match tokio::fs::read(&artifact_path).await {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::NotFound(format!(
                "release artifact not found: {filename}"
            )));
        }
        Err(err) => {
            return Err(AppError::Internal(format!(
                "failed to read release artifact: {err}"
            )));
        }
    };

    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        HeaderName::from_static("x-content-type-options"),
        HeaderValue::from_static("nosniff"),
    );
    let disposition = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
        .unwrap_or_else(|_| HeaderValue::from_static("attachment"));
    headers.insert(CONTENT_DISPOSITION, disposition);

    Ok((StatusCode::OK, headers, bytes))
}
