pub mod api;
pub mod auth;
pub mod db;
pub mod error;
pub mod hub;
pub mod mcp_http;
pub mod release_check;
pub mod service;
pub mod storage;
pub mod wakeup;
pub mod ws;

use std::sync::{Arc, RwLock};

use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, patch, post};
use axum::Router;
use hub::Hub;
use sqlx::SqlitePool;
use std::path::PathBuf;
use storage::BlobStore;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

pub const DEFAULT_MAX_UPLOAD_BYTES: usize = 50 * 1024 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub hub: Hub,
    pub http: reqwest::Client,
    pub storage: Arc<BlobStore>,
    pub max_upload_bytes: usize,
    pub releases_dir: PathBuf,
    pub client_release: Arc<RwLock<Option<String>>>,
}

impl AppState {
    pub fn new(pool: SqlitePool) -> Self {
        let root = std::env::temp_dir().join(format!("alting-uploads-{}", ulid::Ulid::new()));
        Self::with_storage(pool, Arc::new(BlobStore::local(root)), DEFAULT_MAX_UPLOAD_BYTES)
    }

    pub fn with_storage(
        pool: SqlitePool,
        storage: Arc<BlobStore>,
        max_upload_bytes: usize,
    ) -> Self {
        let releases_dir =
            std::env::temp_dir().join(format!("alting-releases-{}", ulid::Ulid::new()));
        Self::with_storage_and_releases(pool, storage, max_upload_bytes, releases_dir)
    }

    pub fn with_storage_and_releases(
        pool: SqlitePool,
        storage: Arc<BlobStore>,
        max_upload_bytes: usize,
        releases_dir: PathBuf,
    ) -> Self {
        Self {
            pool,
            hub: Hub::new(1024),
            http: reqwest::Client::new(),
            storage,
            max_upload_bytes,
            releases_dir,
            client_release: Arc::new(RwLock::new(None)),
        }
    }

    pub fn with_releases_dir(mut self, dir: PathBuf) -> Self {
        self.releases_dir = dir;
        self
    }
}

pub fn build_router(state: AppState) -> Router {
    let upload_body_limit = state.max_upload_bytes.saturating_add(64 * 1024);
    Router::new()
        .route("/health", get(api::health))
        .route("/join/{code}", get(api::join_invite_page))
        .route("/api/v1/auth/bootstrap", post(api::bootstrap_owner))
        .route("/api/v1/auth/register", post(api::register))
        .route("/api/v1/auth/login", post(api::login))
        .route("/api/v1/auth/me", get(api::me).patch(api::update_me))
        .route(
            "/api/v1/attachments",
            post(api::upload_attachment).layer(DefaultBodyLimit::max(upload_body_limit)),
        )
        .route("/api/v1/attachments/{id}", get(api::download_attachment))
        .route("/api/v1/invites", post(api::create_invite))
        .route("/api/v1/agents", post(api::create_agent).get(api::list_agents))
        .route("/api/v1/agents/{id}", patch(api::update_agent))
        .route("/api/v1/principals", get(api::list_principals))
        .route("/api/v1/dms", post(api::open_dm))
        .route(
            "/api/v1/channels",
            get(api::list_channels).post(api::create_channel),
        )
        .route("/api/v1/channels/{id}/join", post(api::join_channel))
        .route(
            "/api/v1/channels/{id}/members",
            post(api::invite_member_to_channel),
        )
        .route(
            "/api/v1/channels/{id}/messages",
            get(api::list_messages).post(api::send_message),
        )
        .route("/api/v1/channels/{id}/read", post(api::mark_channel_read))
        .route(
            "/api/v1/messages/{id}",
            patch(api::update_message).delete(api::delete_message),
        )
        .route("/api/v1/messages/{id}/reactions", post(api::add_reaction))
        .route(
            "/api/v1/messages/{id}/reactions/{emoji}",
            delete(api::remove_reaction),
        )
        .route("/api/v1/channels/{id}/pins", get(api::list_pins))
        .route(
            "/api/v1/channels/{id}/pins/{msg_id}",
            post(api::pin_message).delete(api::unpin_message),
        )
        .route("/api/v1/channels/{id}/activity", post(api::set_channel_activity))
        .route(
            "/api/v1/messages/{id}/pin",
            post(api::pin_message_by_id).delete(api::unpin_message_by_id),
        )
        .route("/api/v1/threads/{id}", get(api::get_thread))
        .route("/api/v1/prompts", post(api::create_prompt))
        .route("/api/v1/prompts/{id}", get(api::get_prompt))
        .route("/api/v1/prompts/{id}/resolve", post(api::resolve_prompt))
        .route("/api/v1/events/wait", get(api::wait_events))
        .route("/api/v1/events/ack", post(api::ack_events))
        .route("/api/v1/search", get(api::search_messages))
        .route("/api/v1/releases/latest", get(api::latest_release))
        .route(
            "/api/v1/releases/download/{filename}",
            get(api::download_release),
        )
        .route("/api/v1/ws", get(ws::ws_handler))
        .route(
            "/mcp",
            post(mcp_http::mcp_post)
                .get(mcp_http::mcp_get_sse)
                .delete(mcp_http::mcp_delete),
        )
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        .with_state(state)
}
