use std::collections::HashSet;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Utc};
use eggman_common::{
    CreateWorkspaceRequest, RenameWorkspaceRequest, SyncEvent, WorkspaceDto,
};
use sqlx::{FromRow, SqliteExecutor, SqlitePool};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ServerError;
use crate::ws::BroadcastEvent;
use crate::AppState;

#[derive(Debug, FromRow)]
struct WorkspaceRow {
    id: String,
    owner_id: String,
    name: String,
    current_revision: i64,
    created_at: String,
    updated_at: String,
}

fn validate_workspace_name(raw: &str) -> Result<String, ServerError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(ServerError::bad_request(
            "INVALID_WORKSPACE_NAME",
            "workspace name must be between 1 and 128 characters",
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ServerError::bad_request(
            "INVALID_WORKSPACE_NAME",
            "workspace name cannot contain control characters",
        ));
    }
    Ok(trimmed.to_owned())
}

fn dto_from_row(row: WorkspaceRow) -> Result<WorkspaceDto, ServerError> {
    let id = Uuid::parse_str(&row.id)
        .map_err(|err| ServerError::Internal(format!("invalid workspace UUID: {err}")))?;
    let owner_id = Uuid::parse_str(&row.owner_id)
        .map_err(|err| ServerError::Internal(format!("invalid owner UUID: {err}")))?;
    let created_at = DateTime::parse_from_rfc3339(&row.created_at)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| ServerError::Internal(format!("invalid created_at timestamp: {err}")))?;
    let updated_at = DateTime::parse_from_rfc3339(&row.updated_at)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| ServerError::Internal(format!("invalid updated_at timestamp: {err}")))?;

    Ok(WorkspaceDto {
        id,
        name: row.name,
        owner_id,
        current_revision: row.current_revision,
        created_at,
        updated_at,
    })
}

/// Fetches a workspace owned by `owner_id`, returning `404 Not Found` otherwise.
pub async fn fetch_owned_workspace<'e, E>(
    executor: E,
    workspace_id: Uuid,
    owner_id: Uuid,
) -> Result<WorkspaceDto, ServerError>
where
    E: SqliteExecutor<'e>,
{
    let row: Option<WorkspaceRow> = sqlx::query_as(
        "SELECT id, owner_id, name, current_revision, created_at, updated_at
         FROM workspaces
         WHERE id = ? AND owner_id = ?",
    )
    .bind(workspace_id.to_string())
    .bind(owner_id.to_string())
    .fetch_optional(executor)
    .await?;

    let ws = row.ok_or_else(|| {
        ServerError::NotFound(format!("workspace '{workspace_id}' not found"))
    })?;
    dto_from_row(ws)
}

/// Convenience helper over `&SqlitePool` for workspace ownership checks.
pub async fn require_owned_workspace(
    pool: &SqlitePool,
    workspace_id: Uuid,
    owner_id: Uuid,
) -> Result<WorkspaceDto, ServerError> {
    fetch_owned_workspace(pool, workspace_id, owner_id).await
}

pub async fn list_workspaces(
    State(state): State<AppState>,
    auth: AuthUser,
) -> Result<Json<Vec<WorkspaceDto>>, ServerError> {
    let rows: Vec<WorkspaceRow> = sqlx::query_as(
        "SELECT id, owner_id, name, current_revision, created_at, updated_at
         FROM workspaces
         WHERE owner_id = ?
         ORDER BY created_at ASC",
    )
    .bind(auth.id.to_string())
    .fetch_all(&state.pool)
    .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(dto_from_row(row)?);
    }
    Ok(Json(out))
}

pub async fn create_workspace(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateWorkspaceRequest>,
) -> Result<(StatusCode, Json<WorkspaceDto>), ServerError> {
    let name = validate_workspace_name(&req.name)?;
    let ws_id = Uuid::new_v4();
    let now = Utc::now();
    let now_str = now.to_rfc3339();

    sqlx::query(
        "INSERT INTO workspaces (id, owner_id, name, current_revision, created_at, updated_at)
         VALUES (?, ?, ?, 0, ?, ?)",
    )
    .bind(ws_id.to_string())
    .bind(auth.id.to_string())
    .bind(&name)
    .bind(&now_str)
    .bind(&now_str)
    .execute(&state.pool)
    .await?;

    let dto = WorkspaceDto {
        id: ws_id,
        name,
        owner_id: auth.id,
        current_revision: 0,
        created_at: now,
        updated_at: now,
    };

    let _ = state.events_tx.send(BroadcastEvent {
        owner_id: auth.id,
        workspace_id: Some(ws_id),
        event: SyncEvent::WorkspaceUpdated {
            workspace: dto.clone(),
        },
    });

    Ok((StatusCode::CREATED, Json(dto)))
}

pub async fn rename_workspace(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Json(req): Json<RenameWorkspaceRequest>,
) -> Result<Json<WorkspaceDto>, ServerError> {
    let name = validate_workspace_name(&req.name)?;
    let existing = require_owned_workspace(&state.pool, workspace_id, auth.id).await?;
    let now = Utc::now();
    let now_str = now.to_rfc3339();

    sqlx::query(
        "UPDATE workspaces
         SET name = ?, updated_at = ?
         WHERE id = ? AND owner_id = ?",
    )
    .bind(&name)
    .bind(&now_str)
    .bind(workspace_id.to_string())
    .bind(auth.id.to_string())
    .execute(&state.pool)
    .await?;

    let updated = WorkspaceDto {
        id: existing.id,
        name,
        owner_id: existing.owner_id,
        current_revision: existing.current_revision,
        created_at: existing.created_at,
        updated_at: now,
    };

    let _ = state.events_tx.send(BroadcastEvent {
        owner_id: auth.id,
        workspace_id: Some(workspace_id),
        event: SyncEvent::WorkspaceUpdated {
            workspace: updated.clone(),
        },
    });

    Ok(Json(updated))
}

pub async fn delete_workspace(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
) -> Result<StatusCode, ServerError> {
    let mut tx = state.pool.begin().await?;

    let candidate_jsons: Vec<String> = sqlx::query_scalar(
        "SELECT fe.chunk_hashes_json
         FROM file_entries fe
         INNER JOIN workspaces w ON w.id = fe.workspace_id
         WHERE w.id = ? AND w.owner_id = ?",
    )
    .bind(workspace_id.to_string())
    .bind(auth.id.to_string())
    .fetch_all(&mut *tx)
    .await?;

    let res = sqlx::query("DELETE FROM workspaces WHERE id = ? AND owner_id = ?")
        .bind(workspace_id.to_string())
        .bind(auth.id.to_string())
        .execute(&mut *tx)
        .await?;

    if res.rows_affected() == 0 {
        tx.rollback().await?;
        return Err(ServerError::NotFound(format!(
            "workspace '{workspace_id}' not found"
        )));
    }

    let mut candidate_hashes = HashSet::new();
    for raw in candidate_jsons {
        if let Ok(hashes) = serde_json::from_str::<Vec<String>>(&raw) {
            for hash in hashes {
                candidate_hashes.insert(hash);
            }
        }
    }

    let orphaned_hashes: Vec<String> = if candidate_hashes.is_empty() {
        Vec::new()
    } else {
        let remaining_jsons: Vec<String> =
            sqlx::query_scalar("SELECT chunk_hashes_json FROM file_entries")
                .fetch_all(&mut *tx)
                .await?;
        let mut referenced_hashes = HashSet::new();
        for raw in remaining_jsons {
            if let Ok(hashes) = serde_json::from_str::<Vec<String>>(&raw) {
                for hash in hashes {
                    referenced_hashes.insert(hash);
                }
            }
        }
        candidate_hashes
            .difference(&referenced_hashes)
            .cloned()
            .collect()
    };

    tx.commit().await?;

    for hash in orphaned_hashes {
        let _ = state.blobs.delete_chunk(&hash).await;
    }

    let _ = state.events_tx.send(BroadcastEvent {
        owner_id: auth.id,
        workspace_id: None,
        event: SyncEvent::WorkspaceDeleted { workspace_id },
    });

    Ok(StatusCode::NO_CONTENT)
}
