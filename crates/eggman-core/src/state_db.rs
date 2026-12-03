use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use eggman_common::EntryKind;
use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{FromRow, SqlitePool};
use uuid::Uuid;

use crate::error::CoreError;

/// Local tracked folder configuration stored in `sync_state.db`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrackedFolder {
    pub id: Uuid,
    pub local_path: PathBuf,
    pub workspace_id: Uuid,
    pub server_url: String,
    pub ignore_patterns: Vec<String>,
    pub paused: bool,
    pub last_synced_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

/// Last known synced state of a file or folder inside a tracked directory.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncedEntry {
    pub folder_id: Uuid,
    pub path: String,
    pub kind: EntryKind,
    pub size_bytes: u64,
    pub content_hash: Option<String>,
    pub revision: i64,
    pub mtime_secs: i64,
    pub mtime_nanos: u32,
    pub deleted: bool,
}

/// Operation kind queued while offline or waiting on unstable writes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PendingOpKind {
    Upload,
    Delete,
    Mkdir,
}

impl PendingOpKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Delete => "delete",
            Self::Mkdir => "mkdir",
        }
    }

    fn from_str(raw: &str) -> Result<Self, CoreError> {
        match raw {
            "upload" => Ok(Self::Upload),
            "delete" => Ok(Self::Delete),
            "mkdir" => Ok(Self::Mkdir),
            other => Err(CoreError::Internal(format!(
                "unknown pending_op kind '{other}'"
            ))),
        }
    }
}

/// Queued local change waiting for connectivity or retry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PendingOp {
    pub id: i64,
    pub folder_id: Uuid,
    pub path: String,
    pub op_kind: PendingOpKind,
    pub queued_at: DateTime<Utc>,
    pub attempts: i64,
    pub last_error: Option<String>,
}

/// Preserved sync conflict flagged for UI visibility.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConflictRecord {
    pub id: Uuid,
    pub folder_id: Uuid,
    pub original_path: String,
    pub conflict_path: String,
    pub remote_revision: i64,
    pub detected_at: DateTime<Utc>,
    pub resolved_at: Option<DateTime<Utc>>,
}

#[derive(Debug, FromRow)]
struct TrackedFolderRow {
    id: String,
    local_path: String,
    workspace_id: String,
    server_url: String,
    ignore_patterns_json: String,
    paused: i64,
    last_synced_at: Option<String>,
    created_at: String,
}

#[derive(Debug, FromRow)]
struct SyncedEntryRow {
    folder_id: String,
    path: String,
    kind: String,
    size_bytes: i64,
    content_hash: Option<String>,
    revision: i64,
    mtime_secs: i64,
    mtime_nanos: i64,
    deleted: i64,
}

#[derive(Debug, FromRow)]
struct PendingOpRow {
    id: i64,
    folder_id: String,
    path: String,
    op_kind: String,
    queued_at: String,
    attempts: i64,
    last_error: Option<String>,
}

#[derive(Debug, FromRow)]
struct ConflictRow {
    id: String,
    folder_id: String,
    original_path: String,
    conflict_path: String,
    remote_revision: i64,
    detected_at: String,
    resolved_at: Option<String>,
}

fn parse_uuid(raw: &str, field: &str) -> Result<Uuid, CoreError> {
    Uuid::parse_str(raw)
        .map_err(|err| CoreError::Internal(format!("invalid UUID for {field}: {err}")))
}

fn parse_dt(raw: &str, field: &str) -> Result<DateTime<Utc>, CoreError> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|err| CoreError::Internal(format!("invalid timestamp for {field}: {err}")))
}

fn folder_from_row(row: TrackedFolderRow) -> Result<TrackedFolder, CoreError> {
    let ignore_patterns: Vec<String> = serde_json::from_str(&row.ignore_patterns_json)
        .map_err(|err| CoreError::Internal(format!("corrupt ignore_patterns_json: {err}")))?;
    Ok(TrackedFolder {
        id: parse_uuid(&row.id, "tracked_folder.id")?,
        local_path: PathBuf::from(row.local_path),
        workspace_id: parse_uuid(&row.workspace_id, "tracked_folder.workspace_id")?,
        server_url: row.server_url,
        ignore_patterns,
        paused: row.paused != 0,
        last_synced_at: row
            .last_synced_at
            .as_deref()
            .map(|s| parse_dt(s, "tracked_folder.last_synced_at"))
            .transpose()?,
        created_at: parse_dt(&row.created_at, "tracked_folder.created_at")?,
    })
}

fn synced_entry_from_row(row: SyncedEntryRow) -> Result<SyncedEntry, CoreError> {
    let kind = match row.kind.as_str() {
        "file" => EntryKind::File,
        "folder" => EntryKind::Folder,
        other => {
            return Err(CoreError::Internal(format!(
                "unknown synced_entry kind '{other}'"
            )));
        }
    };
    let size_bytes = u64::try_from(row.size_bytes)
        .map_err(|_| CoreError::Internal("negative size_bytes in synced_entries".to_owned()))?;
    let mtime_nanos = u32::try_from(row.mtime_nanos)
        .map_err(|_| CoreError::Internal("invalid mtime_nanos in synced_entries".to_owned()))?;

    Ok(SyncedEntry {
        folder_id: parse_uuid(&row.folder_id, "synced_entry.folder_id")?,
        path: row.path,
        kind,
        size_bytes,
        content_hash: row.content_hash,
        revision: row.revision,
        mtime_secs: row.mtime_secs,
        mtime_nanos,
        deleted: row.deleted != 0,
    })
}

fn pending_op_from_row(row: PendingOpRow) -> Result<PendingOp, CoreError> {
    Ok(PendingOp {
        id: row.id,
        folder_id: parse_uuid(&row.folder_id, "pending_op.folder_id")?,
        path: row.path,
        op_kind: PendingOpKind::from_str(&row.op_kind)?,
        queued_at: parse_dt(&row.queued_at, "pending_op.queued_at")?,
        attempts: row.attempts,
        last_error: row.last_error,
    })
}

fn conflict_from_row(row: ConflictRow) -> Result<ConflictRecord, CoreError> {
    Ok(ConflictRecord {
        id: parse_uuid(&row.id, "conflict.id")?,
        folder_id: parse_uuid(&row.folder_id, "conflict.folder_id")?,
        original_path: row.original_path,
        conflict_path: row.conflict_path,
        remote_revision: row.remote_revision,
        detected_at: parse_dt(&row.detected_at, "conflict.detected_at")?,
        resolved_at: row
            .resolved_at
            .as_deref()
            .map(|s| parse_dt(s, "conflict.resolved_at"))
            .transpose()?,
    })
}

/// Persistent SQLite state store (`sync_state.db`) for `eggman-core`.
#[derive(Debug, Clone)]
pub struct StateDb {
    pool: SqlitePool,
}

impl StateDb {
    /// Opens or initializes `sync_state.db` at `db_path` and runs embedded migrations.
    pub async fn open(db_path: &Path) -> Result<Self, CoreError> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let options = SqliteConnectOptions::new()
            .filename(db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5));

        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options)
            .await?;

        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .map_err(|err| CoreError::Internal(format!("sync_state migration failed: {err}")))?;

        Ok(Self { pool })
    }

    /// Registers or updates a tracked local folder.
    pub async fn upsert_tracked_folder(
        &self,
        local_path: &Path,
        workspace_id: Uuid,
        server_url: &str,
        ignore_patterns: &[String],
    ) -> Result<TrackedFolder, CoreError> {
        let canonical = std::fs::canonicalize(local_path).unwrap_or_else(|_| local_path.to_path_buf());
        let local_str = canonical.to_string_lossy().into_owned();
        let ignore_json = serde_json::to_string(ignore_patterns)
            .map_err(|err| CoreError::Internal(format!("serialize ignore_patterns failed: {err}")))?;
        let trimmed_url = server_url.trim().trim_end_matches('/').to_owned();
        let now_str = Utc::now().to_rfc3339();
        let new_id = Uuid::new_v4().to_string();

        sqlx::query(
            "INSERT INTO tracked_folders
             (id, local_path, workspace_id, server_url, ignore_patterns_json, paused, created_at)
             VALUES (?, ?, ?, ?, ?, 0, ?)
             ON CONFLICT(local_path) DO UPDATE SET
                 workspace_id = excluded.workspace_id,
                 server_url = excluded.server_url,
                 ignore_patterns_json = excluded.ignore_patterns_json",
        )
        .bind(&new_id)
        .bind(&local_str)
        .bind(workspace_id.to_string())
        .bind(&trimmed_url)
        .bind(&ignore_json)
        .bind(&now_str)
        .execute(&self.pool)
        .await?;

        let row: TrackedFolderRow = sqlx::query_as(
            "SELECT id, local_path, workspace_id, server_url, ignore_patterns_json,
                    paused, last_synced_at, created_at
             FROM tracked_folders
             WHERE local_path = ?",
        )
        .bind(&local_str)
        .fetch_one(&self.pool)
        .await?;

        folder_from_row(row)
    }

    pub async fn remove_tracked_folder(&self, folder_id: Uuid) -> Result<bool, CoreError> {
        let res = sqlx::query("DELETE FROM tracked_folders WHERE id = ?")
            .bind(folder_id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(res.rows_affected() > 0)
    }

    pub async fn list_tracked_folders(&self) -> Result<Vec<TrackedFolder>, CoreError> {
        let rows: Vec<TrackedFolderRow> = sqlx::query_as(
            "SELECT id, local_path, workspace_id, server_url, ignore_patterns_json,
                    paused, last_synced_at, created_at
             FROM tracked_folders
             ORDER BY created_at ASC",
        )
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(folder_from_row).collect()
    }

    pub async fn get_tracked_folder(&self, folder_id: Uuid) -> Result<Option<TrackedFolder>, CoreError> {
        let row: Option<TrackedFolderRow> = sqlx::query_as(
            "SELECT id, local_path, workspace_id, server_url, ignore_patterns_json,
                    paused, last_synced_at, created_at
             FROM tracked_folders
             WHERE id = ?",
        )
        .bind(folder_id.to_string())
        .fetch_optional(&self.pool)
        .await?;

        row.map(folder_from_row).transpose()
    }

    pub async fn set_folder_paused(&self, folder_id: Uuid, paused: bool) -> Result<(), CoreError> {
        sqlx::query("UPDATE tracked_folders SET paused = ? WHERE id = ?")
            .bind(i64::from(paused))
            .bind(folder_id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn touch_folder_synced(&self, folder_id: Uuid) -> Result<DateTime<Utc>, CoreError> {
        let now = Utc::now();
        sqlx::query("UPDATE tracked_folders SET last_synced_at = ? WHERE id = ?")
            .bind(now.to_rfc3339())
            .bind(folder_id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(now)
    }

    pub async fn get_synced_entry(
        &self,
        folder_id: Uuid,
        path: &str,
    ) -> Result<Option<SyncedEntry>, CoreError> {
        let row: Option<SyncedEntryRow> = sqlx::query_as(
            "SELECT folder_id, path, kind, size_bytes, content_hash, revision,
                    mtime_secs, mtime_nanos, deleted
             FROM synced_entries
             WHERE folder_id = ? AND path = ?",
        )
        .bind(folder_id.to_string())
        .bind(path)
        .fetch_optional(&self.pool)
        .await?;

        row.map(synced_entry_from_row).transpose()
    }

    pub async fn list_synced_entries(&self, folder_id: Uuid) -> Result<Vec<SyncedEntry>, CoreError> {
        let rows: Vec<SyncedEntryRow> = sqlx::query_as(
            "SELECT folder_id, path, kind, size_bytes, content_hash, revision,
                    mtime_secs, mtime_nanos, deleted
             FROM synced_entries
             WHERE folder_id = ?
             ORDER BY path ASC",
        )
        .bind(folder_id.to_string())
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(synced_entry_from_row).collect()
    }

    pub async fn upsert_synced_entry(&self, entry: &SyncedEntry) -> Result<(), CoreError> {
        let kind_str = match entry.kind {
            EntryKind::File => "file",
            EntryKind::Folder => "folder",
        };
        let size_i64 = i64::try_from(entry.size_bytes)
            .map_err(|_| CoreError::Internal("size_bytes exceeds i64".to_owned()))?;

        sqlx::query(
            "INSERT INTO synced_entries
             (folder_id, path, kind, size_bytes, content_hash, revision,
              mtime_secs, mtime_nanos, deleted)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(folder_id, path) DO UPDATE SET
                 kind = excluded.kind,
                 size_bytes = excluded.size_bytes,
                 content_hash = excluded.content_hash,
                 revision = excluded.revision,
                 mtime_secs = excluded.mtime_secs,
                 mtime_nanos = excluded.mtime_nanos,
                 deleted = excluded.deleted",
        )
        .bind(entry.folder_id.to_string())
        .bind(&entry.path)
        .bind(kind_str)
        .bind(size_i64)
        .bind(&entry.content_hash)
        .bind(entry.revision)
        .bind(entry.mtime_secs)
        .bind(i64::from(entry.mtime_nanos))
        .bind(i64::from(entry.deleted))
        .execute(&self.pool)
        .await?;

        Ok(())
    }

    pub async fn delete_synced_entry(&self, folder_id: Uuid, path: &str) -> Result<(), CoreError> {
        sqlx::query("DELETE FROM synced_entries WHERE folder_id = ? AND path = ?")
            .bind(folder_id.to_string())
            .bind(path)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn enqueue_pending_op(
        &self,
        folder_id: Uuid,
        path: &str,
        op_kind: PendingOpKind,
        last_error: Option<&str>,
    ) -> Result<(), CoreError> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO pending_ops (folder_id, path, op_kind, queued_at, attempts, last_error)
             VALUES (?, ?, ?, ?, 0, ?)
             ON CONFLICT(folder_id, path) DO UPDATE SET
                 op_kind = excluded.op_kind,
                 queued_at = excluded.queued_at,
                 last_error = COALESCE(excluded.last_error, pending_ops.last_error)",
        )
        .bind(folder_id.to_string())
        .bind(path)
        .bind(op_kind.as_str())
        .bind(&now)
        .bind(last_error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn list_pending_ops(&self, folder_id: Option<Uuid>) -> Result<Vec<PendingOp>, CoreError> {
        let rows: Vec<PendingOpRow> = match folder_id {
            Some(fid) => {
                sqlx::query_as(
                    "SELECT id, folder_id, path, op_kind, queued_at, attempts, last_error
                     FROM pending_ops
                     WHERE folder_id = ?
                     ORDER BY id ASC",
                )
                .bind(fid.to_string())
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query_as(
                    "SELECT id, folder_id, path, op_kind, queued_at, attempts, last_error
                     FROM pending_ops
                     ORDER BY id ASC",
                )
                .fetch_all(&self.pool)
                .await?
            }
        };

        rows.into_iter().map(pending_op_from_row).collect()
    }

    pub async fn record_pending_op_error(
        &self,
        op_id: i64,
        error_msg: &str,
    ) -> Result<(), CoreError> {
        sqlx::query(
            "UPDATE pending_ops
             SET attempts = attempts + 1, last_error = ?
             WHERE id = ?",
        )
        .bind(error_msg)
        .bind(op_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn remove_pending_op(&self, folder_id: Uuid, path: &str) -> Result<(), CoreError> {
        sqlx::query("DELETE FROM pending_ops WHERE folder_id = ? AND path = ?")
            .bind(folder_id.to_string())
            .bind(path)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn count_pending_ops(&self) -> Result<usize, CoreError> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pending_ops")
            .fetch_one(&self.pool)
            .await?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    pub async fn record_conflict(
        &self,
        folder_id: Uuid,
        original_path: &str,
        conflict_path: &str,
        remote_revision: i64,
    ) -> Result<ConflictRecord, CoreError> {
        let id = Uuid::new_v4();
        let now = Utc::now();
        sqlx::query(
            "INSERT INTO conflicts
             (id, folder_id, original_path, conflict_path, remote_revision, detected_at, resolved_at)
             VALUES (?, ?, ?, ?, ?, ?, NULL)",
        )
        .bind(id.to_string())
        .bind(folder_id.to_string())
        .bind(original_path)
        .bind(conflict_path)
        .bind(remote_revision)
        .bind(now.to_rfc3339())
        .execute(&self.pool)
        .await?;

        Ok(ConflictRecord {
            id,
            folder_id,
            original_path: original_path.to_owned(),
            conflict_path: conflict_path.to_owned(),
            remote_revision,
            detected_at: now,
            resolved_at: None,
        })
    }

    pub async fn list_conflicts(
        &self,
        folder_id: Option<Uuid>,
        include_resolved: bool,
    ) -> Result<Vec<ConflictRecord>, CoreError> {
        let rows: Vec<ConflictRow> = match (folder_id, include_resolved) {
            (Some(fid), true) => {
                sqlx::query_as(
                    "SELECT id, folder_id, original_path, conflict_path, remote_revision,
                            detected_at, resolved_at
                     FROM conflicts
                     WHERE folder_id = ?
                     ORDER BY detected_at DESC",
                )
                .bind(fid.to_string())
                .fetch_all(&self.pool)
                .await?
            }
            (Some(fid), false) => {
                sqlx::query_as(
                    "SELECT id, folder_id, original_path, conflict_path, remote_revision,
                            detected_at, resolved_at
                     FROM conflicts
                     WHERE folder_id = ? AND resolved_at IS NULL
                     ORDER BY detected_at DESC",
                )
                .bind(fid.to_string())
                .fetch_all(&self.pool)
                .await?
            }
            (None, true) => {
                sqlx::query_as(
                    "SELECT id, folder_id, original_path, conflict_path, remote_revision,
                            detected_at, resolved_at
                     FROM conflicts
                     ORDER BY detected_at DESC",
                )
                .fetch_all(&self.pool)
                .await?
            }
            (None, false) => {
                sqlx::query_as(
                    "SELECT id, folder_id, original_path, conflict_path, remote_revision,
                            detected_at, resolved_at
                     FROM conflicts
                     WHERE resolved_at IS NULL
                     ORDER BY detected_at DESC",
                )
                .fetch_all(&self.pool)
                .await?
            }
        };

        rows.into_iter().map(conflict_from_row).collect()
    }

    pub async fn resolve_conflict(&self, conflict_id: Uuid) -> Result<bool, CoreError> {
        let now = Utc::now().to_rfc3339();
        let res = sqlx::query(
            "UPDATE conflicts
             SET resolved_at = COALESCE(resolved_at, ?)
             WHERE id = ?",
        )
        .bind(&now)
        .bind(conflict_id.to_string())
        .execute(&self.pool)
        .await?;
        Ok(res.rows_affected() > 0)
    }
}
