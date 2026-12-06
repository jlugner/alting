use crate::db::{now_millis, parse_invoke_policy, parse_principal_kind, parse_read_scope};
use crate::error::AppError;
use crate::AppState;
use alting_protocol::{
    AgentInvokePolicy, AgentReadScope, PrincipalId, PrincipalKind, TokenId, TokenScope,
};
use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};

#[derive(Debug, Clone)]
pub struct AuthPrincipal {
    pub principal_id: PrincipalId,
    pub kind: PrincipalKind,
    pub handle: String,
    pub display_name: String,
    pub scopes: Vec<TokenScope>,
    pub owner_human_id: Option<PrincipalId>,
    pub read_scope: Option<AgentReadScope>,
    pub invoke_policy: Option<AgentInvokePolicy>,
}

impl AuthPrincipal {
    pub fn has_scope(&self, scope: TokenScope) -> bool {
        self.scopes.contains(&scope)
    }

    pub fn require_scope(&self, scope: TokenScope) -> Result<(), AppError> {
        if self.has_scope(scope) {
            Ok(())
        } else {
            Err(AppError::Forbidden(format!(
                "missing required token scope: {scope}"
            )))
        }
    }
}

impl FromRequestParts<AppState> for AuthPrincipal {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth_header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| AppError::Unauthorized("missing Authorization header".to_string()))?;

        let raw_token = auth_header
            .strip_prefix("Bearer ")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::Unauthorized("expected Bearer token in Authorization header".to_string())
            })?;

        resolve_token(&state.pool, raw_token).await
    }
}

pub fn hash_password(password: &str) -> Result<String, AppError> {
    if password.len() < 8 {
        return Err(AppError::BadRequest(
            "password must be at least 8 characters".to_string(),
        ));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(format!("password hashing failed: {e}")))
}

pub fn verify_password(password: &str, hash: &str) -> Result<bool, AppError> {
    let parsed = PasswordHash::new(hash)
        .map_err(|e| AppError::Internal(format!("invalid stored password hash: {e}")))?;
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

pub fn generate_token() -> (String, String, String) {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    let raw = format!("alt_tok_{}", URL_SAFE_NO_PAD.encode(bytes));
    let prefix = raw.chars().take(16).collect::<String>();
    let hash = hash_token(&raw);
    (raw, prefix, hash)
}

pub fn hash_token(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    hex_encode(&digest)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub async fn issue_token<'e, E>(
    executor: E,
    principal_id: &PrincipalId,
    name: &str,
    scopes: &[TokenScope],
) -> Result<String, AppError>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    let token_id = TokenId::new();
    let (raw, prefix, hash) = generate_token();
    let scopes_json = serde_json::to_string(scopes)
        .map_err(|e| AppError::Internal(format!("failed to serialize scopes: {e}")))?;
    let now = now_millis();

    sqlx::query(
        "INSERT INTO api_tokens (id, principal_id, name, token_prefix, token_hash, scopes_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(token_id.as_str())
    .bind(principal_id.as_str())
    .bind(name)
    .bind(&prefix)
    .bind(&hash)
    .bind(&scopes_json)
    .bind(now)
    .execute(executor)
    .await?;

    Ok(raw)
}

pub async fn resolve_token(pool: &SqlitePool, raw_token: &str) -> Result<AuthPrincipal, AppError> {
    let token_hash = hash_token(raw_token);
    let now = now_millis();

    let row = sqlx::query(
        "SELECT
            t.id AS token_id,
            t.scopes_json,
            t.expires_at,
            t.revoked_at,
            p.id AS principal_id,
            p.kind,
            p.handle,
            p.display_name,
            ac.owner_human_id,
            ac.read_scope,
            ac.invoke_policy,
            ac.is_active
         FROM api_tokens t
         JOIN principals p ON p.id = t.principal_id
         LEFT JOIN agent_configs ac ON ac.principal_id = p.id
         WHERE t.token_hash = ?",
    )
    .bind(&token_hash)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::Unauthorized("invalid API token".to_string()))?;

    let revoked_at: Option<i64> = row.try_get("revoked_at")?;
    if revoked_at.is_some() {
        return Err(AppError::Unauthorized("API token has been revoked".to_string()));
    }

    let expires_at: Option<i64> = row.try_get("expires_at")?;
    if let Some(exp) = expires_at {
        if exp <= now {
            return Err(AppError::Unauthorized("API token has expired".to_string()));
        }
    }

    let kind_str: String = row.try_get("kind")?;
    let kind = parse_principal_kind(&kind_str)?;

    if kind == PrincipalKind::Agent {
        let is_active: Option<i64> = row.try_get("is_active")?;
        if is_active != Some(1) {
            return Err(AppError::Forbidden("agent account is deactivated".to_string()));
        }
    }

    let token_id: String = row.try_get("token_id")?;
    let _ = sqlx::query("UPDATE api_tokens SET last_used_at = ? WHERE id = ?")
        .bind(now)
        .bind(&token_id)
        .execute(pool)
        .await;

    let principal_id_str: String = row.try_get("principal_id")?;
    let principal_id: PrincipalId = principal_id_str
        .parse()
        .map_err(|e| AppError::Internal(format!("invalid principal id in db: {e}")))?;

    let scopes_json: String = row.try_get("scopes_json")?;
    let scopes: Vec<TokenScope> = serde_json::from_str(&scopes_json)
        .map_err(|e| AppError::Internal(format!("invalid token scopes json: {e}")))?;

    let owner_human_id = row
        .try_get::<Option<String>, _>("owner_human_id")?
        .map(|s| s.parse())
        .transpose()
        .map_err(|e| AppError::Internal(format!("invalid owner_human_id in db: {e}")))?;

    let read_scope = row
        .try_get::<Option<String>, _>("read_scope")?
        .map(|s| parse_read_scope(&s))
        .transpose()?;

    let invoke_policy = row
        .try_get::<Option<String>, _>("invoke_policy")?
        .map(|s| parse_invoke_policy(&s))
        .transpose()?;

    Ok(AuthPrincipal {
        principal_id,
        kind,
        handle: row.try_get("handle")?,
        display_name: row.try_get("display_name")?,
        scopes,
        owner_human_id,
        read_scope,
        invoke_policy,
    })
}
