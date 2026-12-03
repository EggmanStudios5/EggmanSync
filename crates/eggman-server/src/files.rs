use std::collections::HashSet;
use std::io::Cursor;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_TYPE, ETAG};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::Json;
use chrono::{DateTime, Utc};
use eggman_common::{
    chunk_reader, hash_bytes, reassemble_to_writer, validate_blake3_hash, CheckChunksRequest,
    CheckChunksResponse, CommitFileRequest, CommitFileResponse, ConflictDetails,
    CreateFolderRequest, DeleteEntryRequest, EntryKind, FileEntryDto, MoveOrRenameRequest,
    RestoreEntryRequest, SafeRelativePath, SyncEvent, WorkspaceManifestResponse,
};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqliteConnection};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ServerError;
use crate::workspaces::fetch_owned_workspace;
use crate::ws::BroadcastEvent;
use crate::AppState;

const MAX_CHECK_HASHES: usize = 10_000;

#[derive(Debug, FromRow)]
struct FileEntryRow {
    id: String,
    workspace_id: String,
    path: String,
    kind: String,
    size_bytes: i64,
    content_hash: Option<String>,
    chunk_hashes_json: String,
    revision: i64,
    modified_at: String,
    deleted_at: Option<String>,
    modified_by_device: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ManifestQuery {
    #[serde(default = "default_true")]
    pub include_deleted: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct UploadFileQuery {
    pub path: String,
    pub base_revision: Option<i64>,
    pub device_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DownloadFileQuery {
    pub path: String,
    #[serde(default)]
    pub inline: bool,
}

#[derive(Debug, Serialize)]
pub struct DeleteEntryResponse {
    pub deleted: bool,
    pub workspace_revision: i64,
}

fn parse_uuid(raw: &str, field: &str) -> Result<Uuid, ServerError> {
    Uuid::parse_str(raw)
        .map_err(|err| ServerError::Internal(format!("invalid UUID for {field}: {err}")))
}

fn parse_dt(raw: &str, field: &str) -> Result<DateTime<Utc>, ServerError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| ServerError::Internal(format!("invalid timestamp for {field}: {err}")))
}

fn entry_dto_from_row(row: FileEntryRow) -> Result<FileEntryDto, ServerError> {
    let kind = match row.kind.as_str() {
        "file" => EntryKind::File,
        "folder" => EntryKind::Folder,
        other => {
            return Err(ServerError::Internal(format!(
                "unknown entry kind '{other}'"
            )));
        }
    };

    let size_bytes = u64::try_from(row.size_bytes)
        .map_err(|_| ServerError::Internal("negative file size in database".to_owned()))?;
    let chunk_hashes: Vec<String> = serde_json::from_str(&row.chunk_hashes_json)
        .map_err(|err| ServerError::Internal(format!("corrupt chunk_hashes_json: {err}")))?;

    Ok(FileEntryDto {
        id: parse_uuid(&row.id, "file_entry.id")?,
        workspace_id: parse_uuid(&row.workspace_id, "file_entry.workspace_id")?,
        path: SafeRelativePath::new(&row.path)?,
        kind,
        size_bytes,
        content_hash: row.content_hash,
        chunk_hashes,
        revision: row.revision,
        modified_at: parse_dt(&row.modified_at, "file_entry.modified_at")?,
        deleted_at: row
            .deleted_at
            .as_deref()
            .map(|s| parse_dt(s, "file_entry.deleted_at"))
            .transpose()?,
        modified_by_device: row.modified_by_device,
    })
}

fn ancestor_paths(path: &str) -> Vec<String> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() <= 1 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(parts.len() - 1);
    let mut acc = String::new();
    for part in &parts[..parts.len() - 1] {
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(part);
        out.push(acc.clone());
    }
    out
}

fn escape_like_prefix(prefix: &str) -> String {
    let mut escaped = String::with_capacity(prefix.len() + 4);
    for ch in prefix.chars() {
        match ch {
            '\\' | '%' | '_' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            _ => escaped.push(ch),
        }
    }
    escaped
}

async fn bump_workspace_revision(
    conn: &mut SqliteConnection,
    workspace_id: Uuid,
) -> Result<i64, ServerError> {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "UPDATE workspaces
         SET current_revision = current_revision + 1, updated_at = ?
         WHERE id = ?",
    )
    .bind(&now)
    .bind(workspace_id.to_string())
    .execute(&mut *conn)
    .await?;

    let rev: i64 = sqlx::query_scalar("SELECT current_revision FROM workspaces WHERE id = ?")
        .bind(workspace_id.to_string())
        .fetch_one(&mut *conn)
        .await?;
    Ok(rev)
}

async fn fetch_entry_by_path(
    conn: &mut SqliteConnection,
    workspace_id: Uuid,
    path: &str,
) -> Result<Option<FileEntryRow>, ServerError> {
    let row: Option<FileEntryRow> = sqlx::query_as(
        "SELECT id, workspace_id, path, kind, size_bytes, content_hash,
                chunk_hashes_json, revision, modified_at, deleted_at, modified_by_device
         FROM file_entries
         WHERE workspace_id = ? AND path = ?",
    )
    .bind(workspace_id.to_string())
    .bind(path)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row)
}

async fn ensure_parent_folders_exist(
    conn: &mut SqliteConnection,
    workspace_id: Uuid,
    target_path: &str,
    device_name: Option<&str>,
) -> Result<(), ServerError> {
    let now = Utc::now().to_rfc3339();
    let ws_str = workspace_id.to_string();

    for anc in ancestor_paths(target_path) {
        if let Some(existing) = fetch_entry_by_path(conn, workspace_id, &anc).await? {
            if existing.kind == "file" && existing.deleted_at.is_none() {
                return Err(ServerError::conflict(format!(
                    "parent path '{anc}' is an existing file"
                )));
            }
            if existing.deleted_at.is_some() || existing.kind == "file" {
                sqlx::query(
                    "UPDATE file_entries
                     SET kind = 'folder',
                         size_bytes = 0,
                         content_hash = NULL,
                         chunk_hashes_json = '[]',
                         revision = revision + 1,
                         modified_at = ?,
                         deleted_at = NULL,
                         modified_by_device = ?
                     WHERE id = ?",
                )
                .bind(&now)
                .bind(device_name)
                .bind(&existing.id)
                .execute(&mut *conn)
                .await?;
            }
        } else {
            let folder_id = Uuid::new_v4().to_string();
            sqlx::query(
                "INSERT INTO file_entries
                 (id, workspace_id, path, kind, size_bytes, content_hash, chunk_hashes_json,
                  revision, modified_at, deleted_at, modified_by_device)
                 VALUES (?, ?, ?, 'folder', 0, NULL, '[]', 1, ?, NULL, ?)",
            )
            .bind(&folder_id)
            .bind(&ws_str)
            .bind(&anc)
            .bind(&now)
            .bind(device_name)
            .execute(&mut *conn)
            .await?;
        }
    }

    Ok(())
}

pub async fn check_chunks(
    State(state): State<AppState>,
    _auth: AuthUser,
    Json(req): Json<CheckChunksRequest>,
) -> Result<Json<CheckChunksResponse>, ServerError> {
    if req.hashes.len() > MAX_CHECK_HASHES {
        return Err(ServerError::bad_request(
            "TOO_MANY_HASHES",
            format!("cannot check more than {MAX_CHECK_HASHES} hashes per request"),
        ));
    }

    let mut seen = HashSet::with_capacity(req.hashes.len());
    let mut missing_hashes = Vec::new();

    for hash in &req.hashes {
        validate_blake3_hash(hash)?;
        if !seen.insert(hash.as_str()) {
            continue;
        }
        if !state.blobs.exists(hash).await? {
            missing_hashes.push(hash.clone());
        }
    }

    Ok(Json(CheckChunksResponse { missing_hashes }))
}

pub async fn put_chunk(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(hash): Path<String>,
    body: Bytes,
) -> Result<StatusCode, ServerError> {
    let created = state.blobs.put_chunk(&hash, body).await?;
    if created {
        Ok(StatusCode::CREATED)
    } else {
        Ok(StatusCode::OK)
    }
}

pub async fn get_chunk(
    State(state): State<AppState>,
    _auth: AuthUser,
    Path(hash): Path<String>,
) -> Result<(HeaderMap, Bytes), ServerError> {
    let bytes = state.blobs.get_chunk(&hash).await?;
    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    Ok((headers, Bytes::from(bytes)))
}

pub async fn get_manifest(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Query(query): Query<ManifestQuery>,
) -> Result<Json<WorkspaceManifestResponse>, ServerError> {
    let workspace = fetch_owned_workspace(&state.pool, workspace_id, auth.id).await?;

    let rows: Vec<FileEntryRow> = if query.include_deleted {
        sqlx::query_as(
            "SELECT id, workspace_id, path, kind, size_bytes, content_hash,
                    chunk_hashes_json, revision, modified_at, deleted_at, modified_by_device
             FROM file_entries
             WHERE workspace_id = ?
             ORDER BY path ASC",
        )
        .bind(workspace_id.to_string())
        .fetch_all(&state.pool)
        .await?
    } else {
        sqlx::query_as(
            "SELECT id, workspace_id, path, kind, size_bytes, content_hash,
                    chunk_hashes_json, revision, modified_at, deleted_at, modified_by_device
             FROM file_entries
             WHERE workspace_id = ? AND deleted_at IS NULL
             ORDER BY path ASC",
        )
        .bind(workspace_id.to_string())
        .fetch_all(&state.pool)
        .await?
    };

    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        entries.push(entry_dto_from_row(row)?);
    }

    Ok(Json(WorkspaceManifestResponse { workspace, entries }))
}

async fn commit_file_inner(
    state: &AppState,
    auth: &AuthUser,
    workspace_id: Uuid,
    req: CommitFileRequest,
) -> Result<CommitFileResponse, ServerError> {
    validate_blake3_hash(&req.content_hash)?;
    for chunk_hash in &req.chunk_hashes {
        validate_blake3_hash(chunk_hash)?;
    }

    if req.size_bytes == 0 {
        if !req.chunk_hashes.is_empty() {
            return Err(ServerError::bad_request(
                "INVALID_CHUNKS",
                "zero-byte files must have an empty chunk_hashes list",
            ));
        }
        let empty_hash = hash_bytes(&[]);
        if req.content_hash != empty_hash {
            return Err(ServerError::bad_request(
                "HASH_MISMATCH",
                format!(
                    "zero-byte file content_hash must equal {empty_hash}"
                ),
            ));
        }
    } else if req.chunk_hashes.is_empty() {
        return Err(ServerError::bad_request(
            "INVALID_CHUNKS",
            "non-empty files must reference at least one chunk",
        ));
    }

    let mut missing = Vec::new();
    let mut stored_size: u64 = 0;
    for chunk_hash in &req.chunk_hashes {
        match state.blobs.chunk_size(chunk_hash).await? {
            Some(sz) => {
                stored_size = stored_size
                    .checked_add(sz)
                    .ok_or_else(|| ServerError::bad_request("SIZE_OVERFLOW", "file too large"))?;
            }
            None => missing.push(chunk_hash.clone()),
        }
    }

    if !missing.is_empty() {
        return Err(ServerError::bad_request_with_details(
            "MISSING_CHUNKS",
            "one or more referenced chunks have not been uploaded",
            serde_json::json!({ "missing_hashes": missing }),
        ));
    }

    if stored_size != req.size_bytes {
        return Err(ServerError::bad_request(
            "SIZE_MISMATCH",
            format!(
                "sum of chunk sizes ({stored_size}) does not match size_bytes ({})",
                req.size_bytes
            ),
        ));
    }

    let size_i64 = i64::try_from(req.size_bytes)
        .map_err(|_| ServerError::bad_request("SIZE_OVERFLOW", "size_bytes exceeds i64"))?;
    let chunk_hashes_json = serde_json::to_string(&req.chunk_hashes)
        .map_err(|err| ServerError::Internal(format!("serialize chunk hashes failed: {err}")))?;
    let modified_at_str = req.modified_at.to_rfc3339();
    let device_name = req
        .device_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| auth.device_name.clone());

    let mut tx = state.pool.begin().await?;
    let ws = fetch_owned_workspace(&mut *tx, workspace_id, auth.id).await?;

    ensure_parent_folders_exist(&mut tx, workspace_id, req.path.as_str(), device_name.as_deref())
        .await?;

    let existing_opt = fetch_entry_by_path(&mut tx, workspace_id, req.path.as_str()).await?;

    let (entry_id, new_revision) = if let Some(existing_row) = existing_opt {
        let existing_dto = entry_dto_from_row(existing_row)?;

        if existing_dto.deleted_at.is_none() && existing_dto.kind == EntryKind::Folder {
            return Err(ServerError::conflict(format!(
                "path '{}' already exists as a folder",
                req.path
            )));
        }

        if existing_dto.deleted_at.is_none() && existing_dto.kind == EntryKind::File {
            if req.base_revision != Some(existing_dto.revision) {
                if existing_dto.content_hash.as_deref() == Some(req.content_hash.as_str()) {
                    tx.rollback().await?;
                    return Ok(CommitFileResponse {
                        entry: existing_dto,
                        workspace_revision: ws.current_revision,
                    });
                }

                let details = ConflictDetails {
                    path: req.path.clone(),
                    expected_base_revision: req.base_revision,
                    current_entry: existing_dto,
                };
                let details_json = serde_json::to_value(&details).map_err(|err| {
                    ServerError::Internal(format!("serialize conflict details failed: {err}"))
                })?;
                return Err(ServerError::conflict_with_details(
                    "file was modified remotely since base_revision",
                    details_json,
                ));
            }
        } else if existing_dto.deleted_at.is_some()
            && req.base_revision.is_some()
            && req.base_revision != Some(existing_dto.revision)
        {
            let details = ConflictDetails {
                path: req.path.clone(),
                expected_base_revision: req.base_revision,
                current_entry: existing_dto,
            };
            let details_json = serde_json::to_value(&details).map_err(|err| {
                ServerError::Internal(format!("serialize conflict details failed: {err}"))
            })?;
            return Err(ServerError::conflict_with_details(
                "file was deleted or modified remotely since base_revision",
                details_json,
            ));
        }

        let next_rev = existing_dto.revision + 1;
        sqlx::query(
            "UPDATE file_entries
             SET kind = 'file',
                 size_bytes = ?,
                 content_hash = ?,
                 chunk_hashes_json = ?,
                 revision = ?,
                 modified_at = ?,
                 deleted_at = NULL,
                 modified_by_device = ?
             WHERE id = ?",
        )
        .bind(size_i64)
        .bind(&req.content_hash)
        .bind(&chunk_hashes_json)
        .bind(next_rev)
        .bind(&modified_at_str)
        .bind(&device_name)
        .bind(existing_dto.id.to_string())
        .execute(&mut *tx)
        .await?;

        (existing_dto.id, next_rev)
    } else {
        let new_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO file_entries
             (id, workspace_id, path, kind, size_bytes, content_hash, chunk_hashes_json,
              revision, modified_at, deleted_at, modified_by_device)
             VALUES (?, ?, ?, 'file', ?, ?, ?, 1, ?, NULL, ?)",
        )
        .bind(new_id.to_string())
        .bind(workspace_id.to_string())
        .bind(req.path.as_str())
        .bind(size_i64)
        .bind(&req.content_hash)
        .bind(&chunk_hashes_json)
        .bind(&modified_at_str)
        .bind(&device_name)
        .execute(&mut *tx)
        .await?;

        (new_id, 1)
    };

    let workspace_revision = bump_workspace_revision(&mut tx, workspace_id).await?;
    tx.commit().await?;

    let entry = FileEntryDto {
        id: entry_id,
        workspace_id,
        path: req.path,
        kind: EntryKind::File,
        size_bytes: req.size_bytes,
        content_hash: Some(req.content_hash),
        chunk_hashes: req.chunk_hashes,
        revision: new_revision,
        modified_at: req.modified_at,
        deleted_at: None,
        modified_by_device: device_name,
    };

    let _ = state.events_tx.send(BroadcastEvent {
        owner_id: auth.id,
        workspace_id: Some(workspace_id),
        event: SyncEvent::FileUpdated {
            workspace_id,
            entry: entry.clone(),
        },
    });

    Ok(CommitFileResponse {
        entry,
        workspace_revision,
    })
}

pub async fn commit_file(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Json(req): Json<CommitFileRequest>,
) -> Result<Json<CommitFileResponse>, ServerError> {
    let res = commit_file_inner(&state, &auth, workspace_id, req).await?;
    Ok(Json(res))
}

pub async fn upload_file(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Query(query): Query<UploadFileQuery>,
    body: Bytes,
) -> Result<Json<CommitFileResponse>, ServerError> {
    let safe_path = SafeRelativePath::new(&query.path)?;
    let _ = fetch_owned_workspace(&state.pool, workspace_id, auth.id).await?;

    let manifest = {
        let mut cursor = Cursor::new(body.as_ref());
        chunk_reader(&mut cursor)?
    };

    let mut chunk_hashes = Vec::with_capacity(manifest.chunks.len());
    for chunk in &manifest.chunks {
        let start = usize::try_from(chunk.offset)
            .map_err(|_| ServerError::bad_request("SIZE_OVERFLOW", "chunk offset overflow"))?;
        let end = start
            .checked_add(chunk.size as usize)
            .ok_or_else(|| ServerError::bad_request("SIZE_OVERFLOW", "chunk range overflow"))?;
        state
            .blobs
            .put_chunk(&chunk.hash, body.slice(start..end))
            .await?;
        chunk_hashes.push(chunk.hash.clone());
    }

    let commit_req = CommitFileRequest {
        path: safe_path,
        size_bytes: manifest.total_size,
        content_hash: manifest.content_hash,
        chunk_hashes,
        base_revision: query.base_revision,
        modified_at: Utc::now(),
        device_name: query.device_name,
    };

    let res = commit_file_inner(&state, &auth, workspace_id, commit_req).await?;
    Ok(Json(res))
}

fn infer_content_type(path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "txt" | "log" | "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "toml" | "yaml" | "yml"
        | "ini" | "conf" => "text/plain; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

pub async fn download_file(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Query(query): Query<DownloadFileQuery>,
) -> Result<(HeaderMap, Bytes), ServerError> {
    let safe_path = SafeRelativePath::new(&query.path)?;
    let _ = fetch_owned_workspace(&state.pool, workspace_id, auth.id).await?;

    let row: Option<FileEntryRow> = sqlx::query_as(
        "SELECT id, workspace_id, path, kind, size_bytes, content_hash,
                chunk_hashes_json, revision, modified_at, deleted_at, modified_by_device
         FROM file_entries
         WHERE workspace_id = ? AND path = ? AND deleted_at IS NULL",
    )
    .bind(workspace_id.to_string())
    .bind(safe_path.as_str())
    .fetch_optional(&state.pool)
    .await?;

    let entry = row
        .map(entry_dto_from_row)
        .transpose()?
        .ok_or_else(|| ServerError::NotFound(format!("file '{}' not found", safe_path)))?;

    if entry.kind != EntryKind::File {
        return Err(ServerError::bad_request(
            "NOT_A_FILE",
            format!("'{}' is a folder, not a file", safe_path),
        ));
    }

    let content_hash = entry
        .content_hash
        .clone()
        .ok_or_else(|| ServerError::Internal("file entry missing content_hash".to_owned()))?;

    let mut chunk_bytes = Vec::with_capacity(entry.chunk_hashes.len());
    for chunk_hash in &entry.chunk_hashes {
        chunk_bytes.push(state.blobs.get_chunk(chunk_hash).await?);
    }

    let mut idx = 0usize;
    let capacity = usize::try_from(entry.size_bytes).unwrap_or(0);
    let mut out = Vec::with_capacity(capacity);
    reassemble_to_writer(
        &content_hash,
        entry.size_bytes,
        &entry.chunk_hashes,
        |_| {
            let data = chunk_bytes
                .get(idx)
                .cloned()
                .ok_or_else(|| {
                    eggman_common::CommonError::Io(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        "chunk index out of bounds",
                    ))
                })?;
            idx += 1;
            Ok(data)
        },
        &mut out,
    )?;

    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static(infer_content_type(safe_path.as_str())),
    );
    if let Ok(etag_val) = HeaderValue::from_str(&format!("\"{content_hash}\"")) {
        headers.insert(ETAG, etag_val);
    }
    let disposition = if query.inline { "inline" } else { "attachment" };
    let clean_name = safe_path.file_name().replace('"', "_");
    if let Ok(disp_val) = HeaderValue::from_str(&format!("{disposition}; filename=\"{clean_name}\"")) {
        headers.insert(CONTENT_DISPOSITION, disp_val);
    }

    Ok((headers, Bytes::from(out)))
}

pub async fn create_folder(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Json(req): Json<CreateFolderRequest>,
) -> Result<(StatusCode, Json<FileEntryDto>), ServerError> {
    let mut tx = state.pool.begin().await?;
    let _ = fetch_owned_workspace(&mut *tx, workspace_id, auth.id).await?;

    ensure_parent_folders_exist(&mut tx, workspace_id, req.path.as_str(), auth.device_name.as_deref())
        .await?;

    let now = Utc::now();
    let now_str = now.to_rfc3339();
    let existing = fetch_entry_by_path(&mut tx, workspace_id, req.path.as_str()).await?;

    let (entry_id, revision, created) = if let Some(row) = existing {
        let dto = entry_dto_from_row(row)?;
        if dto.deleted_at.is_none() && dto.kind == EntryKind::File {
            return Err(ServerError::conflict(format!(
                "path '{}' already exists as a file",
                req.path
            )));
        }
        if dto.deleted_at.is_none() && dto.kind == EntryKind::Folder {
            tx.rollback().await?;
            return Ok((StatusCode::OK, Json(dto)));
        }

        let next_rev = dto.revision + 1;
        sqlx::query(
            "UPDATE file_entries
             SET kind = 'folder',
                 size_bytes = 0,
                 content_hash = NULL,
                 chunk_hashes_json = '[]',
                 revision = ?,
                 modified_at = ?,
                 deleted_at = NULL,
                 modified_by_device = ?
             WHERE id = ?",
        )
        .bind(next_rev)
        .bind(&now_str)
        .bind(&auth.device_name)
        .bind(dto.id.to_string())
        .execute(&mut *tx)
        .await?;

        (dto.id, next_rev, false)
    } else {
        let new_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO file_entries
             (id, workspace_id, path, kind, size_bytes, content_hash, chunk_hashes_json,
              revision, modified_at, deleted_at, modified_by_device)
             VALUES (?, ?, ?, 'folder', 0, NULL, '[]', 1, ?, NULL, ?)",
        )
        .bind(new_id.to_string())
        .bind(workspace_id.to_string())
        .bind(req.path.as_str())
        .bind(&now_str)
        .bind(&auth.device_name)
        .execute(&mut *tx)
        .await?;

        (new_id, 1, true)
    };

    let _ = bump_workspace_revision(&mut tx, workspace_id).await?;
    tx.commit().await?;

    let entry = FileEntryDto {
        id: entry_id,
        workspace_id,
        path: req.path,
        kind: EntryKind::Folder,
        size_bytes: 0,
        content_hash: None,
        chunk_hashes: Vec::new(),
        revision,
        modified_at: now,
        deleted_at: None,
        modified_by_device: auth.device_name.clone(),
    };

    let _ = state.events_tx.send(BroadcastEvent {
        owner_id: auth.id,
        workspace_id: Some(workspace_id),
        event: SyncEvent::FolderCreated {
            workspace_id,
            entry: entry.clone(),
        },
    });

    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(entry)))
}

pub async fn move_or_rename(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Json(req): Json<MoveOrRenameRequest>,
) -> Result<Json<FileEntryDto>, ServerError> {
    if req.from_path == req.to_path {
        return Err(ServerError::bad_request(
            "INVALID_MOVE",
            "from_path and to_path must be different",
        ));
    }

    let descendant_prefix = format!("{}/", req.from_path.as_str());
    if req.to_path.as_str().starts_with(&descendant_prefix) {
        return Err(ServerError::bad_request(
            "INVALID_MOVE",
            "cannot move a folder inside itself",
        ));
    }

    let mut tx = state.pool.begin().await?;
    let _ = fetch_owned_workspace(&mut *tx, workspace_id, auth.id).await?;

    let src_row = fetch_entry_by_path(&mut tx, workspace_id, req.from_path.as_str())
        .await?
        .ok_or_else(|| {
            ServerError::NotFound(format!("entry '{}' not found", req.from_path))
        })?;
    let src_dto = entry_dto_from_row(src_row)?;

    if src_dto.deleted_at.is_some() {
        return Err(ServerError::bad_request(
            "ENTRY_TRASHED",
            "cannot move a trashed entry; restore it first",
        ));
    }

    if let Some(expected_rev) = req.base_revision {
        if expected_rev != src_dto.revision {
            let details = ConflictDetails {
                path: req.from_path.clone(),
                expected_base_revision: Some(expected_rev),
                current_entry: src_dto,
            };
            let details_json = serde_json::to_value(&details).map_err(|err| {
                ServerError::Internal(format!("serialize conflict details failed: {err}"))
            })?;
            return Err(ServerError::conflict_with_details(
                "entry revision changed before move",
                details_json,
            ));
        }
    }

    ensure_parent_folders_exist(&mut tx, workspace_id, req.to_path.as_str(), auth.device_name.as_deref())
        .await?;

    if let Some(dst_row) = fetch_entry_by_path(&mut tx, workspace_id, req.to_path.as_str()).await? {
        if dst_row.deleted_at.is_none() {
            return Err(ServerError::conflict(format!(
                "destination '{}' already exists",
                req.to_path
            )));
        }
        sqlx::query("DELETE FROM file_entries WHERE id = ?")
            .bind(&dst_row.id)
            .execute(&mut *tx)
            .await?;
    }

    let now = Utc::now();
    let now_str = now.to_rfc3339();
    let new_rev = src_dto.revision + 1;

    sqlx::query(
        "UPDATE file_entries
         SET path = ?, revision = ?, modified_at = ?, modified_by_device = ?
         WHERE id = ?",
    )
    .bind(req.to_path.as_str())
    .bind(new_rev)
    .bind(&now_str)
    .bind(&auth.device_name)
    .bind(src_dto.id.to_string())
    .execute(&mut *tx)
    .await?;

    if src_dto.kind == EntryKind::Folder {
        let like_pattern = format!("{}/%", escape_like_prefix(req.from_path.as_str()));
        let children: Vec<FileEntryRow> = sqlx::query_as(
            "SELECT id, workspace_id, path, kind, size_bytes, content_hash,
                    chunk_hashes_json, revision, modified_at, deleted_at, modified_by_device
             FROM file_entries
             WHERE workspace_id = ? AND path LIKE ? ESCAPE '\\'",
        )
        .bind(workspace_id.to_string())
        .bind(&like_pattern)
        .fetch_all(&mut *tx)
        .await?;

        for child in children {
            let suffix = child
                .path
                .strip_prefix(&descendant_prefix)
                .ok_or_else(|| {
                    ServerError::Internal("descendant path prefix mismatch".to_owned())
                })?;
            let new_child_path = SafeRelativePath::new(format!("{}/{}", req.to_path, suffix))?;

            if let Some(existing_dst) =
                fetch_entry_by_path(&mut tx, workspace_id, new_child_path.as_str()).await?
            {
                if existing_dst.deleted_at.is_none() {
                    return Err(ServerError::conflict(format!(
                        "destination '{}' already exists",
                        new_child_path
                    )));
                }
                sqlx::query("DELETE FROM file_entries WHERE id = ?")
                    .bind(&existing_dst.id)
                    .execute(&mut *tx)
                    .await?;
            }

            sqlx::query(
                "UPDATE file_entries
                 SET path = ?, revision = revision + 1, modified_at = ?, modified_by_device = ?
                 WHERE id = ?",
            )
            .bind(new_child_path.as_str())
            .bind(&now_str)
            .bind(&auth.device_name)
            .bind(&child.id)
            .execute(&mut *tx)
            .await?;
        }
    }

    let _ = bump_workspace_revision(&mut tx, workspace_id).await?;
    tx.commit().await?;

    let updated = FileEntryDto {
        id: src_dto.id,
        workspace_id,
        path: req.to_path,
        kind: src_dto.kind,
        size_bytes: src_dto.size_bytes,
        content_hash: src_dto.content_hash,
        chunk_hashes: src_dto.chunk_hashes,
        revision: new_rev,
        modified_at: now,
        deleted_at: None,
        modified_by_device: auth.device_name.clone(),
    };

    let _ = state.events_tx.send(BroadcastEvent {
        owner_id: auth.id,
        workspace_id: Some(workspace_id),
        event: SyncEvent::EntryMoved {
            workspace_id,
            from_path: req.from_path,
            entry: updated.clone(),
        },
    });

    Ok(Json(updated))
}

pub async fn delete_entry(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Json(req): Json<DeleteEntryRequest>,
) -> Result<Json<DeleteEntryResponse>, ServerError> {
    let mut tx = state.pool.begin().await?;
    let _ = fetch_owned_workspace(&mut *tx, workspace_id, auth.id).await?;

    let row = fetch_entry_by_path(&mut tx, workspace_id, req.path.as_str())
        .await?
        .ok_or_else(|| ServerError::NotFound(format!("entry '{}' not found", req.path)))?;
    let dto = entry_dto_from_row(row)?;

    if let Some(expected_rev) = req.base_revision {
        if expected_rev != dto.revision {
            let details = ConflictDetails {
                path: req.path.clone(),
                expected_base_revision: Some(expected_rev),
                current_entry: dto,
            };
            let details_json = serde_json::to_value(&details).map_err(|err| {
                ServerError::Internal(format!("serialize conflict details failed: {err}"))
            })?;
            return Err(ServerError::conflict_with_details(
                "entry revision changed before delete",
                details_json,
            ));
        }
    }

    let now_str = Utc::now().to_rfc3339();
    let new_rev = dto.revision + 1;
    let like_pattern = format!("{}/%", escape_like_prefix(req.path.as_str()));

    if req.permanent {
        sqlx::query("DELETE FROM file_entries WHERE id = ?")
            .bind(dto.id.to_string())
            .execute(&mut *tx)
            .await?;

        if dto.kind == EntryKind::Folder {
            sqlx::query(
                "DELETE FROM file_entries
                 WHERE workspace_id = ? AND path LIKE ? ESCAPE '\\'",
            )
            .bind(workspace_id.to_string())
            .bind(&like_pattern)
            .execute(&mut *tx)
            .await?;
        }
    } else {
        sqlx::query(
            "UPDATE file_entries
             SET deleted_at = COALESCE(deleted_at, ?),
                 revision = ?,
                 modified_at = ?,
                 modified_by_device = ?
             WHERE id = ?",
        )
        .bind(&now_str)
        .bind(new_rev)
        .bind(&now_str)
        .bind(&auth.device_name)
        .bind(dto.id.to_string())
        .execute(&mut *tx)
        .await?;

        if dto.kind == EntryKind::Folder {
            sqlx::query(
                "UPDATE file_entries
                 SET deleted_at = COALESCE(deleted_at, ?),
                     revision = revision + 1,
                     modified_at = ?,
                     modified_by_device = ?
                 WHERE workspace_id = ?
                   AND path LIKE ? ESCAPE '\\'
                   AND deleted_at IS NULL",
            )
            .bind(&now_str)
            .bind(&now_str)
            .bind(&auth.device_name)
            .bind(workspace_id.to_string())
            .bind(&like_pattern)
            .execute(&mut *tx)
            .await?;
        }
    }

    let workspace_revision = bump_workspace_revision(&mut tx, workspace_id).await?;
    tx.commit().await?;

    let _ = state.events_tx.send(BroadcastEvent {
        owner_id: auth.id,
        workspace_id: Some(workspace_id),
        event: SyncEvent::EntryDeleted {
            workspace_id,
            path: req.path,
            revision: new_rev,
            permanent: req.permanent,
        },
    });

    Ok(Json(DeleteEntryResponse {
        deleted: true,
        workspace_revision,
    }))
}

pub async fn restore_entry(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(workspace_id): Path<Uuid>,
    Json(req): Json<RestoreEntryRequest>,
) -> Result<Json<FileEntryDto>, ServerError> {
    let mut tx = state.pool.begin().await?;
    let _ = fetch_owned_workspace(&mut *tx, workspace_id, auth.id).await?;

    let row = fetch_entry_by_path(&mut tx, workspace_id, req.path.as_str())
        .await?
        .ok_or_else(|| ServerError::NotFound(format!("entry '{}' not found", req.path)))?;
    let dto = entry_dto_from_row(row)?;

    if dto.deleted_at.is_none() {
        return Err(ServerError::bad_request(
            "NOT_DELETED",
            format!("entry '{}' is not in trash", req.path),
        ));
    }

    ensure_parent_folders_exist(&mut tx, workspace_id, req.path.as_str(), auth.device_name.as_deref())
        .await?;

    let now = Utc::now();
    let now_str = now.to_rfc3339();
    let new_rev = dto.revision + 1;

    sqlx::query(
        "UPDATE file_entries
         SET deleted_at = NULL,
             revision = ?,
             modified_at = ?,
             modified_by_device = ?
         WHERE id = ?",
    )
    .bind(new_rev)
    .bind(&now_str)
    .bind(&auth.device_name)
    .bind(dto.id.to_string())
    .execute(&mut *tx)
    .await?;

    if dto.kind == EntryKind::Folder {
        let like_pattern = format!("{}/%", escape_like_prefix(req.path.as_str()));
        sqlx::query(
            "UPDATE file_entries
             SET deleted_at = NULL,
                 revision = revision + 1,
                 modified_at = ?,
                 modified_by_device = ?
             WHERE workspace_id = ?
               AND path LIKE ? ESCAPE '\\'
               AND deleted_at IS NOT NULL",
        )
        .bind(&now_str)
        .bind(&auth.device_name)
        .bind(workspace_id.to_string())
        .bind(&like_pattern)
        .execute(&mut *tx)
        .await?;
    }

    let _ = bump_workspace_revision(&mut tx, workspace_id).await?;
    tx.commit().await?;

    let restored = FileEntryDto {
        id: dto.id,
        workspace_id,
        path: dto.path,
        kind: dto.kind,
        size_bytes: dto.size_bytes,
        content_hash: dto.content_hash,
        chunk_hashes: dto.chunk_hashes,
        revision: new_rev,
        modified_at: now,
        deleted_at: None,
        modified_by_device: auth.device_name.clone(),
    };

    let _ = state.events_tx.send(BroadcastEvent {
        owner_id: auth.id,
        workspace_id: Some(workspace_id),
        event: SyncEvent::EntryRestored {
            workspace_id,
            entry: restored.clone(),
        },
    });

    Ok(Json(restored))
}
