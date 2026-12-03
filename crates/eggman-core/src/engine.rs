use std::collections::{BTreeSet, HashMap};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use eggman_common::{
    atomic_reassemble_file, chunk_file, conflict_file_path, read_chunk_at, resolve_within_root,
    sanitize_relative_path, should_ignore_path, CommitFileRequest, DeleteEntryRequest, EntryKind,
    FileChunkManifest, FileEntryDto, SafeRelativePath, EGGMAN_TMP_PREFIX,
};
use uuid::Uuid;
use walkdir::WalkDir;

use crate::client::SyncApiClient;
use crate::error::CoreError;
use crate::stability::{
    snapshot_file, wait_for_stable_file, FileSnapshot, DEFAULT_STABILITY_ATTEMPTS,
    DEFAULT_STABILITY_DELAY,
};
use crate::state_db::{PendingOpKind, StateDb, SyncedEntry, TrackedFolder};

/// Engine parameters controlling device identity and file write-stability checks.
#[derive(Debug, Clone)]
pub struct SyncEngineConfig {
    pub device_name: String,
    pub stability_delay: Duration,
    pub stability_max_attempts: usize,
}

impl SyncEngineConfig {
    pub fn new(device_name: impl Into<String>) -> Self {
        Self {
            device_name: device_name.into(),
            stability_delay: DEFAULT_STABILITY_DELAY,
            stability_max_attempts: DEFAULT_STABILITY_ATTEMPTS,
        }
    }
}

/// Summary counters returned by a sync/reconciliation pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncStats {
    pub uploaded: usize,
    pub downloaded: usize,
    pub deleted_local: usize,
    pub deleted_remote: usize,
    pub conflicts: usize,
    pub chunks_uploaded: usize,
}

impl SyncStats {
    pub fn merge(&mut self, other: Self) {
        self.uploaded += other.uploaded;
        self.downloaded += other.downloaded;
        self.deleted_local += other.deleted_local;
        self.deleted_remote += other.deleted_remote;
        self.conflicts += other.conflicts;
        self.chunks_uploaded += other.chunks_uploaded;
    }
}

#[derive(Debug, Clone)]
struct LocalFsItem {
    abs_path: PathBuf,
    kind: EntryKind,
    snapshot: Option<FileSnapshot>,
}

/// Bidirectional delta-sync reconciliation engine backed by `sync_state.db`.
#[derive(Debug, Clone)]
pub struct SyncEngine {
    state_db: StateDb,
    config: SyncEngineConfig,
}

impl SyncEngine {
    pub fn new(state_db: StateDb, config: SyncEngineConfig) -> Self {
        Self { state_db, config }
    }

    pub fn state_db(&self) -> &StateDb {
        &self.state_db
    }

    pub fn config(&self) -> &SyncEngineConfig {
        &self.config
    }

    /// Replays queued offline operations for `folder`, stopping immediately if
    /// the server becomes unreachable.
    pub async fn drain_pending_ops(
        &self,
        folder: &TrackedFolder,
        client: &SyncApiClient,
    ) -> Result<SyncStats, CoreError> {
        let mut stats = SyncStats::default();
        let ops = self.state_db.list_pending_ops(Some(folder.id)).await?;

        for op in ops {
            let res = self.process_single_path(folder, client, &op.path, &mut stats).await;
            match res {
                Ok(()) => {
                    self.state_db.remove_pending_op(folder.id, &op.path).await?;
                }
                Err(err) if err.is_network_error() || matches!(err, CoreError::UnstableFile { .. }) => {
                    let _ = self
                        .state_db
                        .record_pending_op_error(op.id, &err.to_string())
                        .await;
                    return Err(err);
                }
                Err(err) if matches!(err, CoreError::AuthFailed(_)) => return Err(err),
                Err(err) => {
                    tracing::warn!(
                        folder_id = %folder.id,
                        path = %op.path,
                        error = %err,
                        "dropping non-retryable pending operation"
                    );
                    self.state_db.remove_pending_op(folder.id, &op.path).await?;
                }
            }
        }

        Ok(stats)
    }

    /// Handles a batch of debounced local filesystem paths (from `FolderWatcher`).
    /// Queues affected paths into `pending_ops` if offline or if a file is mid-write.
    pub async fn sync_local_paths(
        &self,
        folder: &TrackedFolder,
        client: &SyncApiClient,
        rel_paths: &[String],
    ) -> Result<SyncStats, CoreError> {
        let mut stats = SyncStats::default();
        if folder.paused {
            return Ok(stats);
        }

        for (idx, rel_path) in rel_paths.iter().enumerate() {
            if should_ignore_path(rel_path, &folder.ignore_patterns) {
                continue;
            }

            let res = self.process_single_path(folder, client, rel_path, &mut stats).await;
            match res {
                Ok(()) => {
                    self.state_db.remove_pending_op(folder.id, rel_path).await?;
                }
                Err(err) if err.is_network_error() || matches!(err, CoreError::UnstableFile { .. }) => {
                    let msg = err.to_string();
                    for remaining in &rel_paths[idx..] {
                        if should_ignore_path(remaining, &folder.ignore_patterns) {
                            continue;
                        }
                        let op_kind = self.infer_pending_kind(folder, remaining);
                        self.state_db
                            .enqueue_pending_op(folder.id, remaining, op_kind, Some(&msg))
                            .await?;
                    }
                    return Err(err);
                }
                Err(err) => return Err(err),
            }
        }

        self.state_db.touch_folder_synced(folder.id).await?;
        Ok(stats)
    }

    fn infer_pending_kind(&self, folder: &TrackedFolder, rel_path: &str) -> PendingOpKind {
        match resolve_within_root(&folder.local_path, rel_path) {
            Ok(abs) => {
                if abs.is_dir() {
                    PendingOpKind::Mkdir
                } else if abs.exists() {
                    PendingOpKind::Upload
                } else {
                    PendingOpKind::Delete
                }
            }
            Err(_) => PendingOpKind::Upload,
        }
    }

    async fn process_single_path(
        &self,
        folder: &TrackedFolder,
        client: &SyncApiClient,
        rel_path: &str,
        stats: &mut SyncStats,
    ) -> Result<(), CoreError> {
        if should_ignore_path(rel_path, &folder.ignore_patterns) {
            return Ok(());
        }

        let abs_path = resolve_within_root(&folder.local_path, rel_path)?;
        let synced_opt = self.state_db.get_synced_entry(folder.id, rel_path).await?;

        match std::fs::symlink_metadata(&abs_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Ok(());
                }
                if meta.is_dir() {
                    let safe = SafeRelativePath::new(rel_path)?;
                    let remote_folder = client.create_folder(folder.workspace_id, safe).await?;
                    self.state_db
                        .upsert_synced_entry(&SyncedEntry {
                            folder_id: folder.id,
                            path: rel_path.to_owned(),
                            kind: EntryKind::Folder,
                            size_bytes: 0,
                            content_hash: None,
                            revision: remote_folder.revision,
                            mtime_secs: 0,
                            mtime_nanos: 0,
                            deleted: false,
                        })
                        .await?;
                    return Ok(());
                }
                if meta.is_file() {
                    let base_revision = synced_opt
                        .filter(|s| !s.deleted && s.kind == EntryKind::File)
                        .map(|s| s.revision);
                    self.upload_local_file(folder, client, rel_path, &abs_path, base_revision, stats)
                        .await?;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if let Some(synced) = synced_opt {
                    if !synced.deleted {
                        let safe = SafeRelativePath::new(rel_path)?;
                        match client
                            .delete_entry(
                                folder.workspace_id,
                                &DeleteEntryRequest {
                                    path: safe,
                                    base_revision: Some(synced.revision),
                                    permanent: false,
                                },
                            )
                            .await
                        {
                            Ok(()) => {
                                stats.deleted_remote += 1;
                            }
                            Err(CoreError::Api { status: 404, .. }) => {}
                            Err(err) => return Err(err),
                        }
                        self.state_db
                            .upsert_synced_entry(&SyncedEntry {
                                folder_id: folder.id,
                                path: rel_path.to_owned(),
                                kind: synced.kind,
                                size_bytes: 0,
                                content_hash: None,
                                revision: synced.revision + 1,
                                mtime_secs: 0,
                                mtime_nanos: 0,
                                deleted: true,
                            })
                            .await?;
                    }
                }
            }
            Err(err) => return Err(CoreError::Io(err)),
        }

        Ok(())
    }

    /// Performs a full bidirectional reconciliation between `folder.local_path`
    /// and the remote workspace manifest.
    pub async fn reconcile_folder(
        &self,
        folder: &TrackedFolder,
        client: &SyncApiClient,
    ) -> Result<SyncStats, CoreError> {
        let mut stats = SyncStats::default();
        if folder.paused {
            return Ok(stats);
        }

        std::fs::create_dir_all(&folder.local_path)?;

        // 1. Drain any pending ops queued while offline.
        let pending_stats = self.drain_pending_ops(folder, client).await?;
        stats.merge(pending_stats);

        // 2. Fetch remote workspace manifest (includes soft-deleted entries).
        let manifest = client.get_manifest(folder.workspace_id).await?;
        let mut remote_map: HashMap<String, FileEntryDto> = HashMap::new();
        for entry in manifest.entries {
            remote_map.insert(entry.path.as_str().to_owned(), entry);
        }

        // 3. Scan local tree (skipping symlinks & ignored paths).
        let local_map = scan_local_folder(&folder.local_path, &folder.ignore_patterns)?;

        // 4. Load last synced entries from local SQLite state.
        let synced_list = self.state_db.list_synced_entries(folder.id).await?;
        let mut synced_map: HashMap<String, SyncedEntry> = HashMap::with_capacity(synced_list.len());
        for s in synced_list {
            synced_map.insert(s.path.clone(), s);
        }

        // 5. Reconcile folders first (remote -> local, then local -> remote).
        for (path, remote) in &remote_map {
            if remote.kind != EntryKind::Folder {
                continue;
            }
            if remote.deleted_at.is_none() && !local_map.contains_key(path) {
                let synced_opt = synced_map.get(path);
                if synced_opt.is_some_and(|s| !s.deleted && s.revision == remote.revision) {
                    // Folder was deleted locally after last sync.
                    let safe = SafeRelativePath::new(path)?;
                    match client
                        .delete_entry(
                            folder.workspace_id,
                            &DeleteEntryRequest {
                                path: safe,
                                base_revision: Some(remote.revision),
                                permanent: false,
                            },
                        )
                        .await
                    {
                        Ok(()) => stats.deleted_remote += 1,
                        Err(CoreError::Api { status: 404, .. }) => {}
                        Err(err) => return Err(err),
                    }
                    self.state_db
                        .upsert_synced_entry(&SyncedEntry {
                            folder_id: folder.id,
                            path: path.clone(),
                            kind: EntryKind::Folder,
                            size_bytes: 0,
                            content_hash: None,
                            revision: remote.revision + 1,
                            mtime_secs: 0,
                            mtime_nanos: 0,
                            deleted: true,
                        })
                        .await?;
                } else {
                    let abs_dir = resolve_within_root(&folder.local_path, path)?;
                    std::fs::create_dir_all(&abs_dir)?;
                    self.state_db
                        .upsert_synced_entry(&SyncedEntry {
                            folder_id: folder.id,
                            path: path.clone(),
                            kind: EntryKind::Folder,
                            size_bytes: 0,
                            content_hash: None,
                            revision: remote.revision,
                            mtime_secs: 0,
                            mtime_nanos: 0,
                            deleted: false,
                        })
                        .await?;
                }
            }
        }

        for (path, local_item) in &local_map {
            if local_item.kind != EntryKind::Folder {
                continue;
            }
            if !remote_map.contains_key(path) {
                if synced_map.get(path).is_some_and(|s| !s.deleted) {
                    // Folder was permanently deleted remotely and is empty locally if no files remain.
                    let _ = std::fs::remove_dir(&local_item.abs_path);
                    self.state_db.delete_synced_entry(folder.id, path).await?;
                } else {
                    let safe = SafeRelativePath::new(path)?;
                    let created = client.create_folder(folder.workspace_id, safe).await?;
                    self.state_db
                        .upsert_synced_entry(&SyncedEntry {
                            folder_id: folder.id,
                            path: path.clone(),
                            kind: EntryKind::Folder,
                            size_bytes: 0,
                            content_hash: None,
                            revision: created.revision,
                            mtime_secs: 0,
                            mtime_nanos: 0,
                            deleted: false,
                        })
                        .await?;
                }
            } else if let Some(remote) = remote_map.get(path) {
                if remote.deleted_at.is_some()
                    && synced_map.get(path).is_some_and(|s| !s.deleted)
                {
                    let _ = std::fs::remove_dir(&local_item.abs_path);
                    self.state_db
                        .upsert_synced_entry(&SyncedEntry {
                            folder_id: folder.id,
                            path: path.clone(),
                            kind: EntryKind::Folder,
                            size_bytes: 0,
                            content_hash: None,
                            revision: remote.revision,
                            mtime_secs: 0,
                            mtime_nanos: 0,
                            deleted: true,
                        })
                        .await?;
                }
            }
        }

        // 6. Reconcile all file paths.
        let mut file_paths = BTreeSet::new();
        for (p, r) in &remote_map {
            if r.kind == EntryKind::File {
                file_paths.insert(p.clone());
            }
        }
        for (p, l) in &local_map {
            if l.kind == EntryKind::File {
                file_paths.insert(p.clone());
            }
        }
        for (p, s) in &synced_map {
            if s.kind == EntryKind::File {
                file_paths.insert(p.clone());
            }
        }

        for path in file_paths {
            let remote_opt = remote_map.get(&path);
            let local_opt = local_map.get(&path).filter(|l| l.kind == EntryKind::File);
            let synced_opt = synced_map.get(&path);

            match (remote_opt, local_opt) {
                // Active file on remote AND exists locally.
                (Some(remote), Some(local)) if remote.deleted_at.is_none() => {
                    let snap = local.snapshot.ok_or_else(|| {
                        CoreError::Internal(format!("missing file snapshot for '{path}'"))
                    })?;

                    let local_unchanged = synced_opt.is_some_and(|s| {
                        !s.deleted
                            && s.kind == EntryKind::File
                            && s.size_bytes == snap.size_bytes
                            && s.mtime_secs == snap.mtime_secs
                            && s.mtime_nanos == snap.mtime_nanos
                    });

                    if local_unchanged {
                        if synced_opt.is_some_and(|s| s.revision == remote.revision) {
                            continue;
                        }
                        self.download_remote_file(folder, client, remote, &mut stats)
                            .await?;
                    } else {
                        let stable_snap = wait_for_stable_file(
                            &local.abs_path,
                            self.config.stability_delay,
                            self.config.stability_max_attempts,
                        )
                        .await?;
                        let local_abs = local.abs_path.clone();
                        let chunk_manifest =
                            tokio::task::spawn_blocking(move || chunk_file(&local_abs))
                                .await
                                .map_err(|err| {
                                    CoreError::Internal(format!("chunk task failed: {err}"))
                                })??;

                        if remote.content_hash.as_deref()
                            == Some(chunk_manifest.content_hash.as_str())
                        {
                            self.state_db
                                .upsert_synced_entry(&SyncedEntry {
                                    folder_id: folder.id,
                                    path: path.clone(),
                                    kind: EntryKind::File,
                                    size_bytes: stable_snap.size_bytes,
                                    content_hash: Some(chunk_manifest.content_hash),
                                    revision: remote.revision,
                                    mtime_secs: stable_snap.mtime_secs,
                                    mtime_nanos: stable_snap.mtime_nanos,
                                    deleted: false,
                                })
                                .await?;
                        } else if synced_opt
                            .is_some_and(|s| !s.deleted && s.revision == remote.revision)
                        {
                            self.upload_manifest_to_server(
                                folder,
                                client,
                                &path,
                                &local.abs_path,
                                stable_snap,
                                chunk_manifest,
                                Some(remote.revision),
                                &mut stats,
                            )
                            .await?;
                        } else {
                            self.handle_conflict(
                                folder,
                                client,
                                &path,
                                &local.abs_path,
                                remote,
                                &mut stats,
                            )
                            .await?;
                        }
                    }
                }

                // Active file on remote, missing locally.
                (Some(remote), None) if remote.deleted_at.is_none() => {
                    let deleted_locally_after_sync = synced_opt
                        .is_some_and(|s| !s.deleted && s.revision == remote.revision);
                    if deleted_locally_after_sync {
                        let safe = SafeRelativePath::new(&path)?;
                        match client
                            .delete_entry(
                                folder.workspace_id,
                                &DeleteEntryRequest {
                                    path: safe,
                                    base_revision: Some(remote.revision),
                                    permanent: false,
                                },
                            )
                            .await
                        {
                            Ok(()) => stats.deleted_remote += 1,
                            Err(CoreError::Api { status: 404, .. }) => {}
                            Err(err) => return Err(err),
                        }
                        self.state_db
                            .upsert_synced_entry(&SyncedEntry {
                                folder_id: folder.id,
                                path: path.clone(),
                                kind: EntryKind::File,
                                size_bytes: 0,
                                content_hash: None,
                                revision: remote.revision + 1,
                                mtime_secs: 0,
                                mtime_nanos: 0,
                                deleted: true,
                            })
                            .await?;
                    } else {
                        self.download_remote_file(folder, client, remote, &mut stats)
                            .await?;
                    }
                }

                // Soft-deleted file on remote, still present locally.
                (Some(remote), Some(local)) => {
                    let snap = local.snapshot.ok_or_else(|| {
                        CoreError::Internal(format!("missing file snapshot for '{path}'"))
                    })?;
                    let local_unchanged = synced_opt.is_some_and(|s| {
                        !s.deleted
                            && s.size_bytes == snap.size_bytes
                            && s.mtime_secs == snap.mtime_secs
                            && s.mtime_nanos == snap.mtime_nanos
                    });
                    if local_unchanged {
                        std::fs::remove_file(&local.abs_path)?;
                        stats.deleted_local += 1;
                        self.state_db
                            .upsert_synced_entry(&SyncedEntry {
                                folder_id: folder.id,
                                path: path.clone(),
                                kind: EntryKind::File,
                                size_bytes: 0,
                                content_hash: None,
                                revision: remote.revision,
                                mtime_secs: 0,
                                mtime_nanos: 0,
                                deleted: true,
                            })
                            .await?;
                    } else {
                        // Local edit or new local file must not be silently discarded.
                        self.upload_local_file(
                            folder,
                            client,
                            &path,
                            &local.abs_path,
                            Some(remote.revision),
                            &mut stats,
                        )
                        .await?;
                    }
                }

                // Soft-deleted on remote and missing locally.
                (Some(remote), None) => {
                    if synced_opt.is_some_and(|s| !s.deleted) {
                        self.state_db
                            .upsert_synced_entry(&SyncedEntry {
                                folder_id: folder.id,
                                path: path.clone(),
                                kind: EntryKind::File,
                                size_bytes: 0,
                                content_hash: None,
                                revision: remote.revision,
                                mtime_secs: 0,
                                mtime_nanos: 0,
                                deleted: true,
                            })
                            .await?;
                    }
                }

                // Local-only file (never on remote, or permanently deleted remotely).
                (None, Some(local)) => {
                    let snap = local.snapshot.ok_or_else(|| {
                        CoreError::Internal(format!("missing file snapshot for '{path}'"))
                    })?;
                    let local_unchanged = synced_opt.is_some_and(|s| {
                        !s.deleted
                            && s.size_bytes == snap.size_bytes
                            && s.mtime_secs == snap.mtime_secs
                            && s.mtime_nanos == snap.mtime_nanos
                    });
                    if local_unchanged {
                        std::fs::remove_file(&local.abs_path)?;
                        stats.deleted_local += 1;
                        self.state_db.delete_synced_entry(folder.id, &path).await?;
                    } else {
                        self.upload_local_file(
                            folder,
                            client,
                            &path,
                            &local.abs_path,
                            None,
                            &mut stats,
                        )
                        .await?;
                    }
                }

                // Absent both locally and remotely.
                (None, None) => {
                    if synced_opt.is_some() {
                        self.state_db.delete_synced_entry(folder.id, &path).await?;
                    }
                }
            }
        }

        self.state_db.touch_folder_synced(folder.id).await?;
        Ok(stats)
    }

    async fn upload_local_file(
        &self,
        folder: &TrackedFolder,
        client: &SyncApiClient,
        rel_path: &str,
        abs_path: &Path,
        base_revision: Option<i64>,
        stats: &mut SyncStats,
    ) -> Result<(), CoreError> {
        let snap = wait_for_stable_file(
            abs_path,
            self.config.stability_delay,
            self.config.stability_max_attempts,
        )
        .await?;

        let path_owned = abs_path.to_path_buf();
        let manifest = tokio::task::spawn_blocking(move || chunk_file(&path_owned))
            .await
            .map_err(|err| CoreError::Internal(format!("chunk task failed: {err}")))??;

        self.upload_manifest_to_server(
            folder,
            client,
            rel_path,
            abs_path,
            snap,
            manifest,
            base_revision,
            stats,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload_manifest_to_server(
        &self,
        folder: &TrackedFolder,
        client: &SyncApiClient,
        rel_path: &str,
        abs_path: &Path,
        snap: FileSnapshot,
        manifest: FileChunkManifest,
        base_revision: Option<i64>,
        stats: &mut SyncStats,
    ) -> Result<(), CoreError> {
        let chunk_hashes: Vec<String> = manifest.chunks.iter().map(|c| c.hash.clone()).collect();
        if !chunk_hashes.is_empty() {
            let check = client.check_chunks(&chunk_hashes).await?;
            let missing: std::collections::HashSet<&str> =
                check.missing_hashes.iter().map(String::as_str).collect();

            let mut uploaded_hashes = std::collections::HashSet::new();
            for chunk in &manifest.chunks {
                if !missing.contains(chunk.hash.as_str()) || !uploaded_hashes.insert(chunk.hash.as_str()) {
                    continue;
                }
                let path_clone = abs_path.to_path_buf();
                let offset = chunk.offset;
                let size = chunk.size;
                let bytes =
                    tokio::task::spawn_blocking(move || read_chunk_at(&path_clone, offset, size))
                        .await
                        .map_err(|err| CoreError::Internal(format!("read chunk failed: {err}")))??;
                client.put_chunk(&chunk.hash, bytes).await?;
                stats.chunks_uploaded += 1;
            }
        }

        let safe_path = SafeRelativePath::new(rel_path)?;
        let modified_at = DateTime::<Utc>::from_timestamp(snap.mtime_secs, snap.mtime_nanos)
            .unwrap_or_else(Utc::now);

        let commit_req = CommitFileRequest {
            path: safe_path,
            size_bytes: manifest.total_size,
            content_hash: manifest.content_hash.clone(),
            chunk_hashes,
            base_revision,
            modified_at,
            device_name: Some(self.config.device_name.clone()),
        };

        match client.commit_file(folder.workspace_id, &commit_req).await {
            Ok(committed) => {
                self.state_db
                    .upsert_synced_entry(&SyncedEntry {
                        folder_id: folder.id,
                        path: rel_path.to_owned(),
                        kind: EntryKind::File,
                        size_bytes: snap.size_bytes,
                        content_hash: Some(manifest.content_hash),
                        revision: committed.entry.revision,
                        mtime_secs: snap.mtime_secs,
                        mtime_nanos: snap.mtime_nanos,
                        deleted: false,
                    })
                    .await?;
                stats.uploaded += 1;
                Ok(())
            }
            Err(CoreError::Conflict(details)) => {
                self.handle_conflict(
                    folder,
                    client,
                    rel_path,
                    abs_path,
                    &details.current_entry,
                    stats,
                )
                .await
            }
            Err(err) => Err(err),
        }
    }

    async fn download_remote_file(
        &self,
        folder: &TrackedFolder,
        client: &SyncApiClient,
        remote: &FileEntryDto,
        stats: &mut SyncStats,
    ) -> Result<(), CoreError> {
        let rel_path = remote.path.as_str();
        let dest_abs = resolve_within_root(&folder.local_path, rel_path)?;
        let content_hash = remote.content_hash.clone().ok_or_else(|| {
            CoreError::Internal(format!("remote file '{rel_path}' missing content_hash"))
        })?;

        let mut chunk_cache: HashMap<String, Vec<u8>> = HashMap::new();
        for hash in &remote.chunk_hashes {
            if !chunk_cache.contains_key(hash) {
                let bytes = client.get_chunk(hash).await?;
                chunk_cache.insert(hash.clone(), bytes);
            }
        }

        let expected_size = remote.size_bytes;
        let chunk_hashes = remote.chunk_hashes.clone();
        let dest_clone = dest_abs.clone();

        tokio::task::spawn_blocking(move || {
            atomic_reassemble_file(
                &dest_clone,
                &content_hash,
                expected_size,
                &chunk_hashes,
                |h| {
                    chunk_cache.get(h).cloned().ok_or_else(|| {
                        eggman_common::CommonError::Io(std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            format!("missing downloaded chunk '{h}'"),
                        ))
                    })
                },
            )
        })
        .await
        .map_err(|err| CoreError::Internal(format!("reassemble task failed: {err}")))??;

        let snap = snapshot_file(&dest_abs)?;
        self.state_db
            .upsert_synced_entry(&SyncedEntry {
                folder_id: folder.id,
                path: rel_path.to_owned(),
                kind: EntryKind::File,
                size_bytes: snap.size_bytes,
                content_hash: remote.content_hash.clone(),
                revision: remote.revision,
                mtime_secs: snap.mtime_secs,
                mtime_nanos: snap.mtime_nanos,
                deleted: false,
            })
            .await?;

        stats.downloaded += 1;
        Ok(())
    }

    async fn handle_conflict(
        &self,
        folder: &TrackedFolder,
        client: &SyncApiClient,
        orig_rel_path: &str,
        local_abs_path: &Path,
        remote_entry: &FileEntryDto,
        stats: &mut SyncStats,
    ) -> Result<(), CoreError> {
        let mut ts = Utc::now().timestamp();
        let mut conflict_rel =
            conflict_file_path(orig_rel_path, &self.config.device_name, ts)?;
        let mut conflict_abs = resolve_within_root(&folder.local_path, &conflict_rel)?;
        if conflict_abs.exists() {
            ts += 1;
            conflict_rel = conflict_file_path(orig_rel_path, &self.config.device_name, ts)?;
            conflict_abs = resolve_within_root(&folder.local_path, &conflict_rel)?;
        }

        // 1. Atomically preserve the local conflicting bytes at the conflict path.
        let src_clone = local_abs_path.to_path_buf();
        let dst_clone = conflict_abs.clone();
        tokio::task::spawn_blocking(move || atomic_copy_file(&src_clone, &dst_clone))
            .await
            .map_err(|err| CoreError::Internal(format!("conflict copy task failed: {err}")))??;

        // 2. Pull the remote version cleanly into the original path.
        self.download_remote_file(folder, client, remote_entry, stats)
            .await?;

        // 3. Record conflict in local SQLite for UI visibility.
        self.state_db
            .record_conflict(folder.id, orig_rel_path, &conflict_rel, remote_entry.revision)
            .await?;
        stats.conflicts += 1;

        // 4. Upload the conflict copy so both versions exist safely on the server too.
        if let Err(err) = Box::pin(self.upload_local_file(
            folder,
            client,
            &conflict_rel,
            &conflict_abs,
            None,
            stats,
        ))
        .await
        {
            if err.is_network_error() {
                self.state_db
                    .enqueue_pending_op(
                        folder.id,
                        &conflict_rel,
                        PendingOpKind::Upload,
                        Some(&err.to_string()),
                    )
                    .await?;
            } else {
                tracing::warn!(
                    conflict_path = %conflict_rel,
                    error = %err,
                    "failed to upload conflict copy"
                );
            }
        }

        Ok(())
    }
}

fn atomic_copy_file(src: &Path, dst: &Path) -> Result<(), CoreError> {
    let bytes = std::fs::read(src)?;
    let parent = match dst.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)?;

    let tmp = parent.join(format!("{EGGMAN_TMP_PREFIX}{}", Uuid::new_v4()));
    let write_res = (|| -> Result<(), std::io::Error> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(&bytes)?;
        f.flush()?;
        f.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(CoreError::Io(err));
    }

    if let Err(err) = std::fs::rename(&tmp, dst) {
        let _ = std::fs::remove_file(&tmp);
        return Err(CoreError::Io(err));
    }

    Ok(())
}

fn scan_local_folder(
    root: &Path,
    custom_ignores: &[String],
) -> Result<HashMap<String, LocalFsItem>, CoreError> {
    let canonical_root = std::fs::canonicalize(root)?;
    let mut items = HashMap::new();

    let walker = WalkDir::new(&canonical_root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            if entry.path_is_symlink() {
                return false;
            }
            let Ok(rel) = entry.path().strip_prefix(&canonical_root) else {
                return false;
            };
            let Some(rel_str) = rel.to_str() else {
                return false;
            };
            let Ok(sanitized) = sanitize_relative_path(rel_str) else {
                return false;
            };
            !should_ignore_path(&sanitized, custom_ignores)
        });

    for entry_res in walker {
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                tracing::debug!(error = %err, "skipping unreadable walkdir entry");
                continue;
            }
        };
        if entry.depth() == 0 || entry.path_is_symlink() {
            continue;
        }

        let Ok(rel) = entry.path().strip_prefix(&canonical_root) else {
            continue;
        };
        let Some(rel_str) = rel.to_str() else {
            continue;
        };
        let Ok(sanitized) = sanitize_relative_path(rel_str) else {
            continue;
        };
        if should_ignore_path(&sanitized, custom_ignores) {
            continue;
        }

        let file_type = entry.file_type();
        if file_type.is_dir() {
            items.insert(
                sanitized,
                LocalFsItem {
                    abs_path: entry.path().to_path_buf(),
                    kind: EntryKind::Folder,
                    snapshot: None,
                },
            );
        } else if file_type.is_file() {
            let snap = snapshot_file(entry.path())?;
            items.insert(
                sanitized,
                LocalFsItem {
                    abs_path: entry.path().to_path_buf(),
                    kind: EntryKind::File,
                    snapshot: Some(snap),
                },
            );
        }
    }

    Ok(items)
}
