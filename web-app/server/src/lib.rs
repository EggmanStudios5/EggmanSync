#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod auth;
pub mod blob_store;
pub mod db;
pub mod error;
pub mod files;
pub mod workspaces;
pub mod ws;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use eggman_common::{ApiErrorResponse, CHUNK_SIZE};
use serde_json::json;
use sqlx::SqlitePool;
use tokio::sync::broadcast;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::auth::load_or_create_jwt_secret;
use crate::blob_store::BlobStore;
use crate::db::{init_pool, seed_admin_if_configured};
use crate::error::ServerError;
use crate::ws::BroadcastEvent;

const MAX_UPLOAD_BODY_BYTES: usize = 256 * 1024 * 1024;
const MAX_CHUNK_BODY_BYTES: usize = CHUNK_SIZE + 64 * 1024;

/// Runtime configuration for `eggman-server`.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind_addr: SocketAddr,
    pub data_dir: PathBuf,
    pub static_dir: Option<PathBuf>,
    pub jwt_secret: Option<String>,
    pub admin_user: Option<String>,
    pub admin_pass: Option<String>,
}

impl ServerConfig {
    /// Reads server configuration from environment variables with safe defaults.
    pub fn from_env() -> Result<Self, ServerError> {
        let bind_raw = std::env::var("EGGMAN_BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_owned());
        let bind_addr: SocketAddr = bind_raw.parse().map_err(|err| {
            ServerError::Internal(format!("invalid EGGMAN_BIND_ADDR '{bind_raw}': {err}"))
        })?;

        let data_dir = std::env::var("EGGMAN_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("./eggman-data"));

        let static_dir = std::env::var("EGGMAN_STATIC_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                let default_dist = PathBuf::from("./web-app/frontend/dist");
                default_dist.join("index.html").is_file().then_some(default_dist)
            });

        let jwt_secret = std::env::var("EGGMAN_JWT_SECRET")
            .ok()
            .filter(|s| !s.trim().is_empty());

        let admin_user = std::env::var("EGGMAN_ADMIN_USER")
            .ok()
            .filter(|s| !s.trim().is_empty());

        let admin_pass = std::env::var("EGGMAN_ADMIN_PASS")
            .ok()
            .filter(|s| !s.is_empty());

        Ok(Self {
            bind_addr,
            data_dir,
            static_dir,
            jwt_secret,
            admin_user,
            admin_pass,
        })
    }
}

/// Shared application state injected into Axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub pool: SqlitePool,
    pub blobs: Arc<BlobStore>,
    pub jwt_secret: Arc<String>,
    pub events_tx: broadcast::Sender<BroadcastEvent>,
}

/// Initializes SQLite, runs embedded migrations, prepares the blob store,
/// optionally seeds an initial admin from environment variables, and builds `AppState`.
pub async fn init_state(config: &ServerConfig) -> Result<AppState, ServerError> {
    std::fs::create_dir_all(&config.data_dir)?;
    let db_path = config.data_dir.join("eggman.db");
    let pool = init_pool(&db_path).await?;
    let blobs = Arc::new(BlobStore::new(config.data_dir.clone())?);
    let jwt_secret = Arc::new(load_or_create_jwt_secret(
        &config.data_dir,
        config.jwt_secret.clone(),
    )?);

    if let (Some(user), Some(pass)) = (&config.admin_user, &config.admin_pass) {
        if seed_admin_if_configured(&pool, user, pass).await? {
            tracing::info!(username = %user, "seeded initial admin account from environment");
        }
    }

    let (events_tx, _) = broadcast::channel(512);

    Ok(AppState {
        pool,
        blobs,
        jwt_secret,
        events_tx,
    })
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok" }))
}

async fn api_not_found() -> (StatusCode, Json<ApiErrorResponse>) {
    (
        StatusCode::NOT_FOUND,
        Json(ApiErrorResponse::new("NOT_FOUND", "API endpoint not found")),
    )
}

async fn no_ui_fallback() -> (StatusCode, &'static str) {
    (
        StatusCode::OK,
        "Eggman Sync API server is running (no static web UI directory configured).",
    )
}

/// Constructs the complete Axum `Router` with API endpoints, WebSocket handler,
/// and static SPA fallback serving.
pub fn build_router(state: AppState, static_dir: Option<PathBuf>) -> Router {
    let api_router = Router::new()
        .route("/health", get(health))
        .route("/auth/setup-status", get(auth::setup_status))
        .route("/auth/setup", post(auth::setup_admin))
        .route("/auth/login", post(auth::login))
        .route("/auth/me", get(auth::me))
        .route(
            "/auth/devices",
            get(auth::list_device_tokens).post(auth::create_device_token),
        )
        .route("/auth/devices/{id}", delete(auth::revoke_device_token))
        .route(
            "/workspaces",
            get(workspaces::list_workspaces).post(workspaces::create_workspace),
        )
        .route(
            "/workspaces/{id}",
            patch(workspaces::rename_workspace).delete(workspaces::delete_workspace),
        )
        .route("/workspaces/{id}/manifest", get(files::get_manifest))
        .route("/workspaces/{id}/files/commit", post(files::commit_file))
        .route(
            "/workspaces/{id}/files/upload",
            post(files::upload_file).layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY_BYTES)),
        )
        .route("/workspaces/{id}/files/download", get(files::download_file))
        .route("/workspaces/{id}/folders", post(files::create_folder))
        .route(
            "/workspaces/{id}/entries/move",
            post(files::move_or_rename),
        )
        .route(
            "/workspaces/{id}/entries/delete",
            post(files::delete_entry),
        )
        .route(
            "/workspaces/{id}/entries/restore",
            post(files::restore_entry),
        )
        .route("/chunks/check", post(files::check_chunks))
        .route(
            "/chunks/{hash}",
            put(files::put_chunk)
                .layer(DefaultBodyLimit::max(MAX_CHUNK_BODY_BYTES))
                .get(files::get_chunk),
        )
        .route("/ws", get(ws::ws_handler))
        .fallback(api_not_found);

    let mut app = Router::new().nest("/api", api_router).with_state(state);

    if let Some(dir) = static_dir {
        let index_path = dir.join("index.html");
        if index_path.is_file() {
            let serve_dir = ServeDir::new(dir).fallback(ServeFile::new(index_path));
            app = app.fallback_service(serve_dir);
        } else {
            app = app.fallback(no_ui_fallback);
        }
    } else {
        app = app.fallback(no_ui_fallback);
    }

    app.layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
}
