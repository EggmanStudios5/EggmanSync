use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use eggman_common::{
    is_conflict_filename, AuthTokenResponse, CreateWorkspaceRequest, SetupAdminRequest,
    WorkspaceDto, CHUNK_SIZE, EGGMAN_TMP_PREFIX,
};
use eggman_core::{
    run_artcraft_autosave_tick, ArtCraftBridge, ArtCraftBridgeConfig, ArtCraftBridgeError,
    ArtCraftProject, DaemonOptions, DefaultArtCraftBridge, StateDb, SyncApiClient, SyncDaemon,
    SyncEngine, SyncEngineConfig,
};
use eggman_server::{build_router, init_state, ServerConfig};
use tempfile::{tempdir, TempDir};
use tokio::sync::oneshot;

struct InProcessServer {
    addr: SocketAddr,
    base_url: String,
    data_dir: PathBuf,
    _temp: Option<TempDir>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for InProcessServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.join.take() {
            h.abort();
        }
    }
}

impl InProcessServer {
    async fn start_new() -> Self {
        let temp = tempdir().unwrap();
        let data_dir = temp.path().join("server_data");
        let srv = Self::start_with(SocketAddr::from(([127, 0, 0, 1], 0)), data_dir, Some(temp)).await;
        srv
    }

    async fn start_with(
        bind_addr: SocketAddr,
        data_dir: PathBuf,
        temp: Option<TempDir>,
    ) -> Self {
        let cfg = ServerConfig {
            bind_addr,
            data_dir: data_dir.clone(),
            static_dir: None,
            jwt_secret: Some("e2e-test-jwt-secret".to_owned()),
            admin_user: None,
            admin_pass: None,
        };
        let state = init_state(&cfg).await.unwrap();
        let router = build_router(state, None);

        let listener = tokio::net::TcpListener::bind(bind_addr).await.unwrap();
        let actual_addr = listener.local_addr().unwrap();

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let join = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = shutdown_rx.await;
                })
                .await;
        });

        Self {
            addr: actual_addr,
            base_url: format!("http://{actual_addr}"),
            data_dir,
            _temp: temp,
            shutdown_tx: Some(shutdown_tx),
            join: Some(join),
        }
    }

    async fn stop(mut self) -> (SocketAddr, PathBuf, Option<TempDir>) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.join.take() {
            let _ = h.await;
        }
        let temp = self._temp.take();
        (self.addr, self.data_dir.clone(), temp)
    }
}

async fn setup_workspace(base_url: &str) -> (String, WorkspaceDto) {
    let http = reqwest::Client::new();
    let setup: AuthTokenResponse = http
        .post(format!("{base_url}/api/auth/setup"))
        .json(&SetupAdminRequest {
            username: "studio".to_owned(),
            password: "studio-password-123".to_owned(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let ws: WorkspaceDto = http
        .post(format!("{base_url}/api/workspaces"))
        .bearer_auth(&setup.access_token)
        .json(&CreateWorkspaceRequest {
            name: "Main".to_owned(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    (setup.access_token, ws)
}

fn fast_engine_config(device_name: &str) -> SyncEngineConfig {
    let mut cfg = SyncEngineConfig::new(device_name);
    cfg.stability_delay = Duration::from_millis(20);
    cfg.stability_max_attempts = 2;
    cfg
}

#[tokio::test]
async fn delta_upload_ignore_rules_and_restart_skips_reupload() {
    let srv = InProcessServer::start_new().await;
    let (token, ws) = setup_workspace(&srv.base_url).await;
    let client = SyncApiClient::new(&srv.base_url, &token).unwrap();

    let local_tmp = tempdir().unwrap();
    let sync_dir = local_tmp.path().join("folder_a");
    let db_path = local_tmp.path().join("sync_state.db");
    std::fs::create_dir_all(sync_dir.join(".git")).unwrap();

    // Multi-chunk file (~1.2 MiB) + ignored junk files.
    let mut payload = vec![0x41u8; CHUNK_SIZE + 200_000];
    let file_path = sync_dir.join("texture.raw");
    std::fs::write(&file_path, &payload).unwrap();
    std::fs::write(sync_dir.join("scratch.tmp"), b"ignore-me").unwrap();
    std::fs::write(sync_dir.join(".DS_Store"), b"ignore-me").unwrap();
    std::fs::write(sync_dir.join(".git/HEAD"), b"ref: refs/heads/main").unwrap();

    let db = StateDb::open(&db_path).await.unwrap();
    let folder = db
        .upsert_tracked_folder(&sync_dir, ws.id, &srv.base_url, &[])
        .await
        .unwrap();

    let engine = SyncEngine::new(db.clone(), fast_engine_config("workstation-a"));
    let first_stats = engine.reconcile_folder(&folder, &client).await.unwrap();
    assert_eq!(first_stats.uploaded, 1);
    assert_eq!(first_stats.chunks_uploaded, 2);

    // Ignored files must never appear in remote manifest.
    let manifest = client.get_manifest(ws.id).await.unwrap();
    assert_eq!(manifest.entries.len(), 1);
    assert_eq!(manifest.entries[0].path.as_str(), "texture.raw");

    // Restarting SyncEngine with the same sync_state.db must do 0 uploads.
    drop(engine);
    drop(db);
    let db_restarted = StateDb::open(&db_path).await.unwrap();
    let folder_restarted = db_restarted.get_tracked_folder(folder.id).await.unwrap().unwrap();
    let engine_restarted = SyncEngine::new(db_restarted, fast_engine_config("workstation-a"));
    let noop_stats = engine_restarted
        .reconcile_folder(&folder_restarted, &client)
        .await
        .unwrap();
    assert_eq!(noop_stats.uploaded, 0);
    assert_eq!(noop_stats.downloaded, 0);
    assert_eq!(noop_stats.chunks_uploaded, 0);

    // Edit 1 byte in chunk 1 (offset > CHUNK_SIZE) -> only 1 delta chunk uploaded!
    tokio::time::sleep(Duration::from_millis(30)).await;
    payload[CHUNK_SIZE + 10] = 0x5A;
    std::fs::write(&file_path, &payload).unwrap();

    let delta_stats = engine_restarted
        .reconcile_folder(&folder_restarted, &client)
        .await
        .unwrap();
    assert_eq!(delta_stats.uploaded, 1);
    assert_eq!(delta_stats.chunks_uploaded, 1);
}

#[tokio::test]
async fn two_devices_bidirectional_sync_atomic_download_and_delete() {
    let srv = InProcessServer::start_new().await;
    let (token, ws) = setup_workspace(&srv.base_url).await;
    let client = SyncApiClient::new(&srv.base_url, &token).unwrap();

    let tmp = tempdir().unwrap();
    let dir_a = tmp.path().join("device_a");
    let dir_b = tmp.path().join("device_b");
    std::fs::create_dir_all(dir_a.join("scenes/act1")).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();

    let db_a = StateDb::open(&tmp.path().join("a.db")).await.unwrap();
    let db_b = StateDb::open(&tmp.path().join("b.db")).await.unwrap();
    let folder_a = db_a
        .upsert_tracked_folder(&dir_a, ws.id, &srv.base_url, &[])
        .await
        .unwrap();
    let folder_b = db_b
        .upsert_tracked_folder(&dir_b, ws.id, &srv.base_url, &[])
        .await
        .unwrap();

    let eng_a = SyncEngine::new(db_a, fast_engine_config("dev-a"));
    let eng_b = SyncEngine::new(db_b, fast_engine_config("dev-b"));

    let expected_bytes = b"artcraft-scene-binary-payload-v1";
    std::fs::write(dir_a.join("scenes/act1/shot.ac"), expected_bytes).unwrap();
    assert_eq!(eng_a.reconcile_folder(&folder_a, &client).await.unwrap().uploaded, 1);

    // Device B pulls atomically and leaves zero .eggman.tmp.* files behind.
    let pull_stats = eng_b.reconcile_folder(&folder_b, &client).await.unwrap();
    assert_eq!(pull_stats.downloaded, 1);
    let b_file = dir_b.join("scenes/act1/shot.ac");
    assert_eq!(std::fs::read(&b_file).unwrap(), expected_bytes);

    let leftovers: Vec<_> = std::fs::read_dir(dir_b.join("scenes/act1"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(EGGMAN_TMP_PREFIX))
        .collect();
    assert!(leftovers.is_empty());

    // Device B deletes the file -> Device A propagates deletion locally.
    std::fs::remove_file(&b_file).unwrap();
    let del_b = eng_b.reconcile_folder(&folder_b, &client).await.unwrap();
    assert_eq!(del_b.deleted_remote, 1);

    let sync_a = eng_a.reconcile_folder(&folder_a, &client).await.unwrap();
    assert_eq!(sync_a.deleted_local, 1);
    assert!(!dir_a.join("scenes/act1/shot.ac").exists());
}

#[tokio::test]
async fn conflict_preserves_local_copy_pulls_remote_and_records_conflict() {
    let srv = InProcessServer::start_new().await;
    let (token, ws) = setup_workspace(&srv.base_url).await;
    let client = SyncApiClient::new(&srv.base_url, &token).unwrap();

    let tmp = tempdir().unwrap();
    let dir_a = tmp.path().join("a");
    let dir_b = tmp.path().join("b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();

    let db_a = StateDb::open(&tmp.path().join("a.db")).await.unwrap();
    let db_b = StateDb::open(&tmp.path().join("b.db")).await.unwrap();
    let folder_a = db_a
        .upsert_tracked_folder(&dir_a, ws.id, &srv.base_url, &[])
        .await
        .unwrap();
    let folder_b = db_b
        .upsert_tracked_folder(&dir_b, ws.id, &srv.base_url, &[])
        .await
        .unwrap();

    let eng_a = SyncEngine::new(db_a.clone(), fast_engine_config("studio-a"));
    let eng_b = SyncEngine::new(db_b.clone(), fast_engine_config("studio-b"));

    // Base version synced to both devices.
    std::fs::write(dir_a.join("scene.txt"), b"base-v1").unwrap();
    eng_a.reconcile_folder(&folder_a, &client).await.unwrap();
    eng_b.reconcile_folder(&folder_b, &client).await.unwrap();

    // Device A updates and pushes rev 2.
    tokio::time::sleep(Duration::from_millis(30)).await;
    std::fs::write(dir_a.join("scene.txt"), b"remote-winner-v2").unwrap();
    eng_a.reconcile_folder(&folder_a, &client).await.unwrap();

    // Device B edits offline without pulling rev 2, then syncs -> must preserve conflict.
    tokio::time::sleep(Duration::from_millis(30)).await;
    std::fs::write(dir_b.join("scene.txt"), b"local-b-divergent-edit").unwrap();
    let conflict_stats = eng_b.reconcile_folder(&folder_b, &client).await.unwrap();
    assert_eq!(conflict_stats.conflicts, 1);

    // Original path on Device B now matches remote v2.
    assert_eq!(
        std::fs::read(dir_b.join("scene.txt")).unwrap(),
        b"remote-winner-v2"
    );

    // Local StateDb flagged the conflict and preserved local bytes in a conflict file.
    let conflicts = db_b.list_conflicts(Some(folder_b.id), false).await.unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].original_path, "scene.txt");
    assert!(is_conflict_filename(&conflicts[0].conflict_path));
    assert!(conflicts[0].conflict_path.contains("studio-b"));
    assert_eq!(
        std::fs::read(dir_b.join(&conflicts[0].conflict_path)).unwrap(),
        b"local-b-divergent-edit"
    );

    // Conflict copy was also backed up to the server.
    let manifest = client.get_manifest(ws.id).await.unwrap();
    assert!(manifest
        .entries
        .iter()
        .any(|e| e.path.as_str() == conflicts[0].conflict_path));
}

#[tokio::test]
async fn offline_queues_changes_and_reconciles_after_server_returns() {
    let srv = InProcessServer::start_new().await;
    let (token, ws) = setup_workspace(&srv.base_url).await;
    let client = SyncApiClient::new(&srv.base_url, &token).unwrap();

    let tmp = tempdir().unwrap();
    let sync_dir = tmp.path().join("offline_folder");
    std::fs::create_dir_all(&sync_dir).unwrap();
    let db = StateDb::open(&tmp.path().join("offline.db")).await.unwrap();
    let folder = db
        .upsert_tracked_folder(&sync_dir, ws.id, &srv.base_url, &[])
        .await
        .unwrap();
    let engine = SyncEngine::new(db.clone(), fast_engine_config("laptop"));

    // Initial sync while online.
    engine.reconcile_folder(&folder, &client).await.unwrap();

    // Stop the server to simulate offline outage.
    let (addr, data_dir, temp_guard) = srv.stop().await;

    std::fs::write(sync_dir.join("offline_sketch.txt"), b"drawn-on-plane").unwrap();
    let offline_err = engine
        .sync_local_paths(&folder, &client, &["offline_sketch.txt".to_owned()])
        .await
        .unwrap_err();
    assert!(offline_err.is_network_error());
    assert_eq!(db.count_pending_ops().await.unwrap(), 1);

    // Server comes back up on the same address & data_dir.
    let _restarted = InProcessServer::start_with(addr, data_dir, temp_guard).await;

    let retry_stats = engine.reconcile_folder(&folder, &client).await.unwrap();
    assert_eq!(retry_stats.uploaded, 1);
    assert_eq!(db.count_pending_ops().await.unwrap(), 0);

    let manifest = client.get_manifest(ws.id).await.unwrap();
    assert!(manifest
        .entries
        .iter()
        .any(|e| e.path.as_str() == "offline_sketch.txt"));
}

#[tokio::test]
async fn live_watcher_daemon_syncs_new_file_automatically() {
    let srv = InProcessServer::start_new().await;
    let (token, ws) = setup_workspace(&srv.base_url).await;
    let client = SyncApiClient::new(&srv.base_url, &token).unwrap();

    let tmp = tempdir().unwrap();
    let watch_dir = tmp.path().join("watched");
    std::fs::create_dir_all(&watch_dir).unwrap();

    let mut opts = DaemonOptions::new(tmp.path().join("daemon.db"), "live-box", &token);
    opts.debounce_window = Duration::from_millis(150);
    opts.stability_delay = Duration::from_millis(50);
    opts.initial_backoff = Duration::from_millis(100);
    opts.max_backoff = Duration::from_secs(2);

    let bridge = Arc::new(DefaultArtCraftBridge::from_config(&opts.artcraft_config));
    let daemon = SyncDaemon::start(opts, bridge).await.unwrap();
    daemon
        .add_folder(watch_dir.clone(), ws.id, srv.base_url.clone(), vec![])
        .await
        .unwrap();

    // Allow watcher registration & initial reconcile to settle.
    tokio::time::sleep(Duration::from_millis(150)).await;
    std::fs::write(watch_dir.join("auto_synced.txt"), b"watcher-picked-this-up").unwrap();

    let mut synced = false;
    for _ in 0..40 {
        let manifest = client.get_manifest(ws.id).await.unwrap();
        if manifest
            .entries
            .iter()
            .any(|e| e.path.as_str() == "auto_synced.txt" && e.deleted_at.is_none())
        {
            synced = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    daemon.shutdown().await.unwrap();
    assert!(synced, "expected live watcher daemon to upload new file");
}

struct FailingBridge;

#[async_trait]
impl ArtCraftBridge for FailingBridge {
    fn name(&self) -> &'static str {
        "failing-test-bridge"
    }

    async fn poll_open_projects(&self) -> Result<Vec<ArtCraftProject>, ArtCraftBridgeError> {
        Err(ArtCraftBridgeError::Unavailable(
            "ArtCraft not running".to_owned(),
        ))
    }

    async fn trigger_clean_save(
        &self,
        _project: &ArtCraftProject,
    ) -> Result<(), ArtCraftBridgeError> {
        Err(ArtCraftBridgeError::CommandFailed("refused".to_owned()))
    }
}

#[tokio::test]
async fn artcraft_bridge_is_decoupled_and_handles_autosave_safely() {
    let tmp = tempdir().unwrap();
    let synced_root = tmp.path().join("art_projects");
    let control_dir = tmp.path().join("control");
    std::fs::create_dir_all(&synced_root).unwrap();
    std::fs::create_dir_all(&control_dir).unwrap();

    // Failing bridge returns 0 cleanly without panicking.
    let count_fail = run_artcraft_autosave_tick(&FailingBridge, std::slice::from_ref(&synced_root)).await;
    assert_eq!(count_fail, 0);

    // DefaultArtCraftBridge polls dirty project inside synced_root and writes save-request JSON.
    let dirty_proj_path = synced_root.join("character.pc");
    let outside_proj_path = tmp.path().join("outside.pc");
    std::fs::write(&dirty_proj_path, b"project").unwrap();
    std::fs::write(&outside_proj_path, b"outside").unwrap();

    let status_payload = serde_json::json!([
        {
            "app_name": "PhotoCraft",
            "project_path": dirty_proj_path,
            "is_dirty": true
        },
        {
            "app_name": "CadCraft",
            "project_path": outside_proj_path,
            "is_dirty": true
        }
    ]);
    std::fs::write(
        control_dir.join("apps.status.json"),
        serde_json::to_vec_pretty(&status_payload).unwrap(),
    )
    .unwrap();

    let cfg = ArtCraftBridgeConfig {
        enabled: true,
        autosave_interval_secs: 60,
        control_dir: Some(control_dir.clone()),
        cli_binaries: vec![],
    };
    let bridge = DefaultArtCraftBridge::from_config(&cfg);
    let saved = run_artcraft_autosave_tick(&bridge, std::slice::from_ref(&synced_root)).await;
    assert_eq!(saved, 1);

    let request_file = control_dir.join("PhotoCraft.save-request.json");
    assert!(request_file.is_file());
    let req_json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&request_file).unwrap()).unwrap();
    assert_eq!(req_json["action"], "clean_save");
    assert_eq!(Path::new(req_json["project_path"].as_str().unwrap()), dirty_proj_path);
}
