use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use eggman_common::{FolderSyncConfig, SyncEvent};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch, Mutex};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;

use crate::artcraft::{run_artcraft_autosave_tick, ArtCraftBridge, ArtCraftBridgeConfig};
use crate::client::SyncApiClient;
use crate::engine::{SyncEngine, SyncEngineConfig};
use crate::error::CoreError;
use crate::stability::DEFAULT_STABILITY_DELAY;
use crate::state_db::{ConflictRecord, PendingOp, StateDb, TrackedFolder};
use crate::watcher::{FolderWatcher, WatchEvent, DEFAULT_DEBOUNCE_WINDOW};

/// Overall connectivity/activity state reported by `SyncDaemon`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DaemonConnectionState {
    Online,
    Syncing,
    Paused,
    Offline,
    AuthError,
}

/// Live snapshot consumed by the desktop UI and system tray.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonStatusSnapshot {
    pub connection: DaemonConnectionState,
    pub paused: bool,
    pub pending_ops: usize,
    pub unresolved_conflicts: usize,
    pub tracked_folders: Vec<TrackedFolder>,
    pub artcraft_config: ArtCraftBridgeConfig,
    pub last_error: Option<String>,
    pub last_sync_at: Option<DateTime<Utc>>,
}

/// Configuration options for launching `SyncDaemon`.
#[derive(Debug, Clone)]
pub struct DaemonOptions {
    pub state_db_path: PathBuf,
    pub device_name: String,
    pub auth_token: String,
    pub debounce_window: Duration,
    pub stability_delay: Duration,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    pub artcraft_config: ArtCraftBridgeConfig,
}

impl DaemonOptions {
    pub fn new(
        state_db_path: PathBuf,
        device_name: impl Into<String>,
        auth_token: impl Into<String>,
    ) -> Self {
        Self {
            state_db_path,
            device_name: device_name.into(),
            auth_token: auth_token.into(),
            debounce_window: DEFAULT_DEBOUNCE_WINDOW,
            stability_delay: DEFAULT_STABILITY_DELAY,
            initial_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(60),
            artcraft_config: ArtCraftBridgeConfig::default(),
        }
    }
}

enum DaemonCommand {
    ReconcileAll,
    ReconcileFolder(Uuid),
    RefreshWatchers,
    SetPaused(bool),
    RefreshAuth,
}

struct DaemonInner {
    state_db: StateDb,
    engine: SyncEngine,
    options: DaemonOptions,
    auth_token: RwLock<String>,
    paused: AtomicBool,
    artcraft_bridge: Arc<dyn ArtCraftBridge>,
    artcraft_config: RwLock<ArtCraftBridgeConfig>,
    status_tx: watch::Sender<DaemonStatusSnapshot>,
    cmd_tx: mpsc::UnboundedSender<DaemonCommand>,
    shutdown_tx: watch::Sender<bool>,
}

/// Background synchronization daemon managing file watching, WebSocket push
/// updates, offline retry backoff, and optional ArtCraft autosave integration.
#[derive(Clone)]
pub struct SyncDaemon {
    inner: Arc<DaemonInner>,
    coordinator_handle: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl SyncDaemon {
    /// Starts the daemon, opens `sync_state.db`, begins watching persisted folders,
    /// and spawns the background reconciliation / WebSocket / ArtCraft loops.
    pub async fn start(
        options: DaemonOptions,
        artcraft_bridge: Arc<dyn ArtCraftBridge>,
    ) -> Result<Self, CoreError> {
        let state_db = StateDb::open(&options.state_db_path).await?;
        let mut engine_cfg = SyncEngineConfig::new(options.device_name.clone());
        engine_cfg.stability_delay = options.stability_delay;
        let engine = SyncEngine::new(state_db.clone(), engine_cfg);

        let tracked_folders = state_db.list_tracked_folders().await?;
        let pending_ops = state_db.count_pending_ops().await?;
        let unresolved_conflicts = state_db.list_conflicts(None, false).await?.len();

        let initial_snapshot = DaemonStatusSnapshot {
            connection: DaemonConnectionState::Online,
            paused: false,
            pending_ops,
            unresolved_conflicts,
            tracked_folders,
            artcraft_config: options.artcraft_config.clone(),
            last_error: None,
            last_sync_at: None,
        };

        let (status_tx, _) = watch::channel(initial_snapshot);
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (watch_tx, watch_rx) = mpsc::unbounded_channel();

        let watcher = FolderWatcher::start(options.debounce_window, watch_tx)?;

        let inner = Arc::new(DaemonInner {
            state_db,
            engine,
            auth_token: RwLock::new(options.auth_token.clone()),
            paused: AtomicBool::new(false),
            artcraft_bridge,
            artcraft_config: RwLock::new(options.artcraft_config.clone()),
            options,
            status_tx,
            cmd_tx,
            shutdown_tx,
        });

        let inner_clone = Arc::clone(&inner);
        let handle = tokio::spawn(async move {
            run_coordinator(inner_clone, watcher, watch_rx, cmd_rx, shutdown_rx).await;
        });

        Ok(Self {
            inner,
            coordinator_handle: Arc::new(Mutex::new(Some(handle))),
        })
    }

    /// Registers a directory for syncing, writes `<local_path>/.eggmansync`,
    /// starts watching it, and triggers an immediate sync.
    pub async fn add_folder(
        &self,
        local_path: PathBuf,
        workspace_id: Uuid,
        server_url: String,
        ignore_patterns: Vec<String>,
    ) -> Result<TrackedFolder, CoreError> {
        let cfg = FolderSyncConfig::new(workspace_id, server_url.clone(), ignore_patterns.clone())?;
        cfg.save_to_dir(&local_path)?;

        let folder = self
            .inner
            .state_db
            .upsert_tracked_folder(&local_path, workspace_id, &cfg.server_url, &cfg.ignore_patterns)
            .await?;

        let _ = self.inner.cmd_tx.send(DaemonCommand::RefreshWatchers);
        let _ = self
            .inner
            .cmd_tx
            .send(DaemonCommand::ReconcileFolder(folder.id));
        self.refresh_status(None, None).await;
        Ok(folder)
    }

    /// Loads `<local_path>/.eggmansync` and registers the folder for syncing.
    pub async fn add_folder_from_config(
        &self,
        local_path: PathBuf,
    ) -> Result<TrackedFolder, CoreError> {
        let cfg = FolderSyncConfig::load_from_dir(&local_path)?;
        let folder = self
            .inner
            .state_db
            .upsert_tracked_folder(&local_path, cfg.workspace_id, &cfg.server_url, &cfg.ignore_patterns)
            .await?;

        let _ = self.inner.cmd_tx.send(DaemonCommand::RefreshWatchers);
        let _ = self
            .inner
            .cmd_tx
            .send(DaemonCommand::ReconcileFolder(folder.id));
        self.refresh_status(None, None).await;
        Ok(folder)
    }

    pub async fn remove_folder(&self, folder_id: Uuid) -> Result<(), CoreError> {
        self.inner.state_db.remove_tracked_folder(folder_id).await?;
        let _ = self.inner.cmd_tx.send(DaemonCommand::RefreshWatchers);
        self.refresh_status(None, None).await;
        Ok(())
    }

    pub async fn list_folders(&self) -> Result<Vec<TrackedFolder>, CoreError> {
        self.inner.state_db.list_tracked_folders().await
    }

    pub async fn list_pending_ops(&self) -> Result<Vec<PendingOp>, CoreError> {
        self.inner.state_db.list_pending_ops(None).await
    }

    pub async fn list_conflicts(
        &self,
        include_resolved: bool,
    ) -> Result<Vec<ConflictRecord>, CoreError> {
        self.inner
            .state_db
            .list_conflicts(None, include_resolved)
            .await
    }

    pub async fn resolve_conflict(&self, conflict_id: Uuid) -> Result<(), CoreError> {
        self.inner.state_db.resolve_conflict(conflict_id).await?;
        self.refresh_status(None, None).await;
        Ok(())
    }

    pub fn pause(&self) {
        self.inner.paused.store(true, Ordering::SeqCst);
        let _ = self.inner.cmd_tx.send(DaemonCommand::SetPaused(true));
    }

    pub fn resume(&self) {
        self.inner.paused.store(false, Ordering::SeqCst);
        let _ = self.inner.cmd_tx.send(DaemonCommand::SetPaused(false));
    }

    pub fn is_paused(&self) -> bool {
        self.inner.paused.load(Ordering::SeqCst)
    }

    pub fn set_auth_token(&self, token: impl Into<String>) {
        if let Ok(mut guard) = self.inner.auth_token.write() {
            *guard = token.into();
        }
        let _ = self.inner.cmd_tx.send(DaemonCommand::RefreshAuth);
    }

    pub fn set_artcraft_config(&self, config: ArtCraftBridgeConfig) {
        if let Ok(mut guard) = self.inner.artcraft_config.write() {
            *guard = config;
        }
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            update_snapshot(&inner, None, None).await;
        });
    }

    pub fn trigger_sync_now(&self) -> Result<(), CoreError> {
        self.inner
            .cmd_tx
            .send(DaemonCommand::ReconcileAll)
            .map_err(|_| CoreError::Internal("daemon command channel closed".to_owned()))
    }

    pub fn status(&self) -> DaemonStatusSnapshot {
        self.inner.status_tx.borrow().clone()
    }

    pub fn subscribe_status(&self) -> watch::Receiver<DaemonStatusSnapshot> {
        self.inner.status_tx.subscribe()
    }

    /// Gracefully shuts down the background coordinator and watcher.
    pub async fn shutdown(&self) -> Result<(), CoreError> {
        let _ = self.inner.shutdown_tx.send(true);
        let handle = self.coordinator_handle.lock().await.take();
        if let Some(h) = handle {
            let _ = h.await;
        }
        Ok(())
    }

    async fn refresh_status(
        &self,
        connection_override: Option<DaemonConnectionState>,
        last_error: Option<Option<String>>,
    ) {
        update_snapshot(&self.inner, connection_override, last_error).await;
    }
}

async fn update_snapshot(
    inner: &DaemonInner,
    connection_override: Option<DaemonConnectionState>,
    last_error: Option<Option<String>>,
) {
    let tracked_folders = inner.state_db.list_tracked_folders().await.unwrap_or_default();
    let pending_ops = inner.state_db.count_pending_ops().await.unwrap_or(0);
    let unresolved_conflicts = inner
        .state_db
        .list_conflicts(None, false)
        .await
        .map(|c| c.len())
        .unwrap_or(0);
    let paused = inner.paused.load(Ordering::SeqCst);
    let artcraft_config = inner
        .artcraft_config
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();

    let prev = inner.status_tx.borrow().clone();
    let connection = if paused {
        DaemonConnectionState::Paused
    } else {
        connection_override.unwrap_or(prev.connection)
    };
    let last_sync_at = tracked_folders
        .iter()
        .filter_map(|f| f.last_synced_at)
        .max()
        .or(prev.last_sync_at);

    let next = DaemonStatusSnapshot {
        connection,
        paused,
        pending_ops,
        unresolved_conflicts,
        tracked_folders,
        artcraft_config,
        last_error: last_error.unwrap_or(prev.last_error),
        last_sync_at,
    };
    let _ = inner.status_tx.send(next);
}

fn current_token(inner: &DaemonInner) -> String {
    inner
        .auth_token
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

async fn run_coordinator(
    inner: Arc<DaemonInner>,
    mut watcher: FolderWatcher,
    mut watch_rx: mpsc::UnboundedReceiver<WatchEvent>,
    mut cmd_rx: mpsc::UnboundedReceiver<DaemonCommand>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut ws_tasks: HashMap<Uuid, JoinHandle<()>> = HashMap::new();
    let mut watched_ids: Vec<Uuid> = Vec::new();
    let mut backoff = inner.options.initial_backoff;
    let mut offline_mode = false;

    sync_watchers_and_ws(
        &inner,
        &mut watcher,
        &mut watched_ids,
        &mut ws_tasks,
        &shutdown_rx,
    )
    .await;

    // Initial reconciliation on startup.
    if !inner.paused.load(Ordering::SeqCst) {
        if let Err(err) = reconcile_all_folders(&inner).await {
            if err.is_network_error() {
                offline_mode = true;
            }
        }
    }

    let retry_sleep = tokio::time::sleep(backoff);
    tokio::pin!(retry_sleep);

    let mut artcraft_tick = tokio::time::interval(Duration::from_secs(10));
    let mut last_artcraft_run = std::time::Instant::now();

    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            Some(watch_ev) = watch_rx.recv() => {
                if inner.paused.load(Ordering::SeqCst) {
                    continue;
                }
                if let Ok(Some(folder)) = inner.state_db.get_tracked_folder(watch_ev.folder_id).await {
                    if folder.paused {
                        continue;
                    }
                    let token = current_token(&inner);
                    if let Ok(client) = SyncApiClient::new(&folder.server_url, token) {
                        update_snapshot(&inner, Some(DaemonConnectionState::Syncing), None).await;
                        match inner.engine.sync_local_paths(&folder, &client, &watch_ev.rel_paths).await {
                            Ok(_) => {
                                offline_mode = false;
                                backoff = inner.options.initial_backoff;
                                update_snapshot(&inner, Some(DaemonConnectionState::Online), Some(None)).await;
                            }
                            Err(err) if err.is_network_error() => {
                                offline_mode = true;
                                retry_sleep.as_mut().reset(tokio::time::Instant::now() + backoff);
                                update_snapshot(&inner, Some(DaemonConnectionState::Offline), Some(Some(err.to_string()))).await;
                            }
                            Err(err) if matches!(err, CoreError::AuthFailed(_)) => {
                                update_snapshot(&inner, Some(DaemonConnectionState::AuthError), Some(Some(err.to_string()))).await;
                            }
                            Err(err) => {
                                update_snapshot(&inner, Some(DaemonConnectionState::Online), Some(Some(err.to_string()))).await;
                            }
                        }
                    }
                }
            }
            Some(cmd) = cmd_rx.recv() => {
                match cmd {
                    DaemonCommand::RefreshWatchers => {
                        sync_watchers_and_ws(&inner, &mut watcher, &mut watched_ids, &mut ws_tasks, &shutdown_rx).await;
                    }
                    DaemonCommand::SetPaused(paused) => {
                        if paused {
                            update_snapshot(&inner, Some(DaemonConnectionState::Paused), None).await;
                        } else {
                            let _ = inner.cmd_tx.send(DaemonCommand::ReconcileAll);
                        }
                    }
                    DaemonCommand::RefreshAuth => {
                        for (_, h) in ws_tasks.drain() {
                            h.abort();
                        }
                        sync_watchers_and_ws(&inner, &mut watcher, &mut watched_ids, &mut ws_tasks, &shutdown_rx).await;
                        if !inner.paused.load(Ordering::SeqCst) {
                            let _ = inner.cmd_tx.send(DaemonCommand::ReconcileAll);
                        }
                    }
                    DaemonCommand::ReconcileAll => {
                        if inner.paused.load(Ordering::SeqCst) {
                            continue;
                        }
                        match reconcile_all_folders(&inner).await {
                            Ok(()) => {
                                offline_mode = false;
                                backoff = inner.options.initial_backoff;
                            }
                            Err(err) if err.is_network_error() => {
                                offline_mode = true;
                                retry_sleep.as_mut().reset(tokio::time::Instant::now() + backoff);
                            }
                            Err(_) => {}
                        }
                    }
                    DaemonCommand::ReconcileFolder(folder_id) => {
                        if inner.paused.load(Ordering::SeqCst) {
                            continue;
                        }
                        if let Ok(Some(folder)) = inner.state_db.get_tracked_folder(folder_id).await {
                            if !folder.paused {
                                match reconcile_one_folder(&inner, &folder).await {
                                    Ok(()) => {
                                        offline_mode = false;
                                        backoff = inner.options.initial_backoff;
                                    }
                                    Err(err) if err.is_network_error() => {
                                        offline_mode = true;
                                        retry_sleep.as_mut().reset(tokio::time::Instant::now() + backoff);
                                    }
                                    Err(_) => {}
                                }
                            }
                        }
                    }
                }
            }
            () = &mut retry_sleep => {
                if !inner.paused.load(Ordering::SeqCst) {
                    let pending = inner.state_db.count_pending_ops().await.unwrap_or(0);
                    if offline_mode || pending > 0 {
                        match reconcile_all_folders(&inner).await {
                            Ok(()) => {
                                offline_mode = false;
                                backoff = inner.options.initial_backoff;
                            }
                            Err(err) if err.is_network_error() => {
                                offline_mode = true;
                                backoff = (backoff * 2).min(inner.options.max_backoff);
                            }
                            Err(_) => {}
                        }
                    }
                }
                let next_wait = if offline_mode { backoff } else { inner.options.max_backoff };
                retry_sleep.as_mut().reset(tokio::time::Instant::now() + next_wait);
            }
            _ = artcraft_tick.tick() => {
                let cfg = inner.artcraft_config.read().map(|g| g.clone()).unwrap_or_default();
                if cfg.enabled && !inner.paused.load(Ordering::SeqCst) {
                    let interval = Duration::from_secs(cfg.autosave_interval_secs.max(5));
                    if last_artcraft_run.elapsed() >= interval {
                        last_artcraft_run = std::time::Instant::now();
                        let roots: Vec<PathBuf> = inner
                            .state_db
                            .list_tracked_folders()
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .map(|f| f.local_path)
                            .collect();
                        let _ = run_artcraft_autosave_tick(inner.artcraft_bridge.as_ref(), &roots).await;
                    }
                }
            }
        }
    }

    for (_, handle) in ws_tasks.drain() {
        handle.abort();
    }
}

async fn reconcile_one_folder(inner: &DaemonInner, folder: &TrackedFolder) -> Result<(), CoreError> {
    let token = current_token(inner);
    let client = SyncApiClient::new(&folder.server_url, token)?;
    update_snapshot(inner, Some(DaemonConnectionState::Syncing), None).await;
    match inner.engine.reconcile_folder(folder, &client).await {
        Ok(_) => {
            update_snapshot(inner, Some(DaemonConnectionState::Online), Some(None)).await;
            Ok(())
        }
        Err(err) if err.is_network_error() => {
            update_snapshot(
                inner,
                Some(DaemonConnectionState::Offline),
                Some(Some(err.to_string())),
            )
            .await;
            Err(err)
        }
        Err(err) if matches!(err, CoreError::AuthFailed(_)) => {
            update_snapshot(
                inner,
                Some(DaemonConnectionState::AuthError),
                Some(Some(err.to_string())),
            )
            .await;
            Err(err)
        }
        Err(err) => {
            update_snapshot(
                inner,
                Some(DaemonConnectionState::Online),
                Some(Some(err.to_string())),
            )
            .await;
            Err(err)
        }
    }
}

async fn reconcile_all_folders(inner: &DaemonInner) -> Result<(), CoreError> {
    let folders = inner.state_db.list_tracked_folders().await?;
    let mut first_err: Option<CoreError> = None;

    for folder in folders {
        if folder.paused {
            continue;
        }
        if let Err(err) = reconcile_one_folder(inner, &folder).await {
            if first_err.is_none() {
                first_err = Some(err);
            }
        }
    }

    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

async fn sync_watchers_and_ws(
    inner: &Arc<DaemonInner>,
    watcher: &mut FolderWatcher,
    watched_ids: &mut Vec<Uuid>,
    ws_tasks: &mut HashMap<Uuid, JoinHandle<()>>,
    shutdown_rx: &watch::Receiver<bool>,
) {
    let folders = inner.state_db.list_tracked_folders().await.unwrap_or_default();
    let active_ids: Vec<Uuid> = folders.iter().map(|f| f.id).collect();

    for old_id in watched_ids.iter().copied() {
        if !active_ids.contains(&old_id) {
            let _ = watcher.unwatch_folder(old_id);
            if let Some(h) = ws_tasks.remove(&old_id) {
                h.abort();
            }
        }
    }

    for folder in &folders {
        if !watched_ids.contains(&folder.id) {
            if let Err(err) = watcher.watch_folder(
                folder.id,
                folder.local_path.clone(),
                folder.ignore_patterns.clone(),
            ) {
                tracing::warn!(
                    folder_id = %folder.id,
                    path = %folder.local_path.display(),
                    error = %err,
                    "failed to register directory watcher"
                );
            }
        }

        if let std::collections::hash_map::Entry::Vacant(entry) = ws_tasks.entry(folder.id) {
            let inner_ws = Arc::clone(inner);
            let folder_clone = folder.clone();
            let shutdown_ws = shutdown_rx.clone();
            let handle = tokio::spawn(async move {
                run_ws_listener(inner_ws, folder_clone, shutdown_ws).await;
            });
            entry.insert(handle);
        }
    }

    *watched_ids = active_ids;
}

async fn run_ws_listener(
    inner: Arc<DaemonInner>,
    folder: TrackedFolder,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut backoff = inner.options.initial_backoff;

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        let token = current_token(&inner);
        let ws_url = match SyncApiClient::new(&folder.server_url, token) {
            Ok(client) => client.ws_url(Some(folder.workspace_id)),
            Err(_) => break,
        };

        let connect_fut = tokio_tungstenite::connect_async(&ws_url);
        let connected = tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return;
                }
                continue;
            }
            res = connect_fut => res,
        };

        match connected {
            Ok((mut stream, _)) => {
                backoff = inner.options.initial_backoff;
                loop {
                    tokio::select! {
                        changed = shutdown_rx.changed() => {
                            if changed.is_err() || *shutdown_rx.borrow() {
                                return;
                            }
                        }
                        frame = stream.next() => {
                            match frame {
                                Some(Ok(WsMessage::Text(text))) => {
                                    if let Ok(event) = serde_json::from_str::<SyncEvent>(&text) {
                                        if !matches!(event, SyncEvent::Ping { .. }) {
                                            let _ = inner.cmd_tx.send(DaemonCommand::ReconcileFolder(folder.id));
                                        }
                                    }
                                }
                                Some(Ok(WsMessage::Close(_))) | None => break,
                                Some(Ok(_)) => {}
                                Some(Err(_)) => break,
                            }
                        }
                    }
                }
            }
            Err(_) => {
                // Reconnect with exponential backoff.
            }
        }

        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return;
                }
            }
            () = tokio::time::sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(inner.options.max_backoff);
    }
}
