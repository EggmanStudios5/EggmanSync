use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::response::Response;
use chrono::Utc;
use eggman_common::SyncEvent;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ServerError;
use crate::workspaces::require_owned_workspace;
use crate::AppState;

/// Internal broadcast envelope routed only to matching authenticated connections.
#[derive(Debug, Clone)]
pub struct BroadcastEvent {
    pub owner_id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub event: SyncEvent,
}

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    pub workspace_id: Option<Uuid>,
}

pub async fn ws_handler(
    State(state): State<AppState>,
    auth: AuthUser,
    Query(query): Query<WsQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, ServerError> {
    if let Some(ws_id) = query.workspace_id {
        let _ = require_owned_workspace(&state.pool, ws_id, auth.id).await?;
    }

    Ok(ws.on_upgrade(move |socket| handle_socket(socket, state, auth, query.workspace_id)))
}

async fn handle_socket(
    socket: WebSocket,
    state: AppState,
    auth: AuthUser,
    filter_workspace_id: Option<Uuid>,
) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.events_tx.subscribe();
    let mut heartbeat = tokio::time::interval(Duration::from_secs(30));
    heartbeat.tick().await;

    loop {
        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Ok(broadcast) => {
                        if broadcast.owner_id != auth.id {
                            continue;
                        }
                        if let Some(filter_ws) = filter_workspace_id {
                            if let Some(ev_ws) = broadcast.workspace_id {
                                if ev_ws != filter_ws {
                                    continue;
                                }
                            }
                        }
                        match serde_json::to_string(&broadcast.event) {
                            Ok(payload) => {
                                if sender.send(Message::Text(payload.into())).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                tracing::error!(error = %err, "failed to serialize SyncEvent");
                            }
                        }
                    }
                    Err(RecvError::Lagged(skipped)) => {
                        tracing::warn!(
                            user_id = %auth.id,
                            skipped,
                            "WebSocket subscriber lagged; continuing"
                        );
                    }
                    Err(RecvError::Closed) => break,
                }
            }
            _ = heartbeat.tick() => {
                let ping = SyncEvent::Ping { timestamp: Utc::now() };
                if let Ok(payload) = serde_json::to_string(&ping) {
                    if sender.send(Message::Text(payload.into())).await.is_err() {
                        break;
                    }
                }
            }
            incoming = receiver.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(bytes))) => {
                        if sender.send(Message::Pong(bytes)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(err)) => {
                        tracing::debug!(error = %err, "WebSocket read error");
                        break;
                    }
                }
            }
        }
    }
}
