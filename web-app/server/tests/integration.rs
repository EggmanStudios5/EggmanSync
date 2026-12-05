use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use chrono::Utc;
use eggman_common::{
    blob_relative_path, chunk_file, hash_bytes, ApiErrorResponse, AuthTokenResponse,
    CheckChunksRequest, CheckChunksResponse, CommitFileRequest, CommitFileResponse,
    ConflictDetails, CreateDeviceTokenRequest, CreateDeviceTokenResponse, CreateFolderRequest,
    CreateWorkspaceRequest, DeleteEntryRequest, DeviceTokenDto, EntryKind, FileEntryDto,
    LoginRequest, MoveOrRenameRequest, RestoreEntryRequest, SafeRelativePath, SetupAdminRequest,
    SetupStatusResponse, SyncEvent, WorkspaceDto, WorkspaceManifestResponse, CHUNK_SIZE,
};
use eggman_server::{build_router, init_state, ServerConfig};
use futures_util::StreamExt;
use reqwest::StatusCode;
use tempfile::{tempdir, TempDir};
use tokio::sync::oneshot;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use uuid::Uuid;

struct TestServer {
    base_url: String,
    ws_url: String,
    data_dir: PathBuf,
    _temp: TempDir,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(handle) = self.join.take() {
            handle.abort();
        }
    }
}

async fn spawn_test_server(
    static_dir: Option<PathBuf>,
    admin_creds: Option<(&str, &str)>,
) -> TestServer {
    let temp = tempdir().unwrap();
    let data_dir = temp.path().join("data");

    let config = ServerConfig {
        bind_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        data_dir: data_dir.clone(),
        static_dir: static_dir.clone(),
        jwt_secret: Some("test-jwt-secret-key-for-eggman-sync".to_owned()),
        admin_user: admin_creds.map(|(u, _)| u.to_owned()),
        admin_pass: admin_creds.map(|(_, p)| p.to_owned()),
    };

    let state = init_state(&config).await.unwrap();
    let router = build_router(state, static_dir);

    let listener = tokio::net::TcpListener::bind(config.bind_addr)
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let join = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    TestServer {
        base_url: format!("http://{addr}"),
        ws_url: format!("ws://{addr}"),
        data_dir,
        _temp: temp,
        shutdown_tx: Some(shutdown_tx),
        join: Some(join),
    }
}

async fn setup_and_login_client(srv: &TestServer) -> (reqwest::Client, String, WorkspaceDto) {
    let client = reqwest::Client::new();

    let setup_res = client
        .post(format!("{}/api/auth/setup", srv.base_url))
        .json(&SetupAdminRequest {
            username: "admin".to_owned(),
            password: "correct-horse-battery".to_owned(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(setup_res.status(), StatusCode::CREATED);
    let auth: AuthTokenResponse = setup_res.json().await.unwrap();

    let ws_res = client
        .post(format!("{}/api/workspaces", srv.base_url))
        .bearer_auth(&auth.access_token)
        .json(&CreateWorkspaceRequest {
            name: "Studio".to_owned(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(ws_res.status(), StatusCode::CREATED);
    let workspace: WorkspaceDto = ws_res.json().await.unwrap();

    (client, auth.access_token, workspace)
}

#[tokio::test]
async fn auth_setup_locks_after_first_admin_and_device_token_revocation() {
    let srv = spawn_test_server(None, None).await;
    let client = reqwest::Client::new();

    let status: SetupStatusResponse = client
        .get(format!("{}/api/auth/setup-status", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(status.needs_setup);

    let setup_res = client
        .post(format!("{}/api/auth/setup", srv.base_url))
        .json(&SetupAdminRequest {
            username: "eggman".to_owned(),
            password: "super-secret-password".to_owned(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(setup_res.status(), StatusCode::CREATED);
    let auth: AuthTokenResponse = setup_res.json().await.unwrap();
    assert_eq!(auth.user.username, "eggman");
    assert!(auth.user.is_admin);

    let status_after: SetupStatusResponse = client
        .get(format!("{}/api/auth/setup-status", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!status_after.needs_setup);

    // Second setup attempt must be permanently locked (403 Forbidden).
    let second_setup = client
        .post(format!("{}/api/auth/setup", srv.base_url))
        .json(&SetupAdminRequest {
            username: "attacker".to_owned(),
            password: "another-password".to_owned(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(second_setup.status(), StatusCode::FORBIDDEN);

    // Bad password fails with 401; valid password succeeds.
    let bad_login = client
        .post(format!("{}/api/auth/login", srv.base_url))
        .json(&LoginRequest {
            username: "eggman".to_owned(),
            password: "wrong-password".to_owned(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(bad_login.status(), StatusCode::UNAUTHORIZED);

    let good_login = client
        .post(format!("{}/api/auth/login", srv.base_url))
        .json(&LoginRequest {
            username: "eggman".to_owned(),
            password: "super-secret-password".to_owned(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(good_login.status(), StatusCode::OK);

    // Mint device token, use it, list it, then revoke it.
    let dev_res = client
        .post(format!("{}/api/auth/devices", srv.base_url))
        .bearer_auth(&auth.access_token)
        .json(&CreateDeviceTokenRequest {
            device_name: "studio-workstation".to_owned(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(dev_res.status(), StatusCode::CREATED);
    let created_dev: CreateDeviceTokenResponse = dev_res.json().await.unwrap();
    assert!(created_dev.token.starts_with("egm_"));

    let me_res = client
        .get(format!("{}/api/auth/me", srv.base_url))
        .bearer_auth(&created_dev.token)
        .send()
        .await
        .unwrap();
    assert_eq!(me_res.status(), StatusCode::OK);

    let devices: Vec<DeviceTokenDto> = client
        .get(format!("{}/api/auth/devices", srv.base_url))
        .bearer_auth(&auth.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(devices.len(), 1);
    assert!(devices[0].last_used_at.is_some());
    assert!(devices[0].revoked_at.is_none());

    let revoke_res = client
        .delete(format!(
            "{}/api/auth/devices/{}",
            srv.base_url, created_dev.device.id
        ))
        .bearer_auth(&auth.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(revoke_res.status(), StatusCode::NO_CONTENT);

    let revoked_me = client
        .get(format!("{}/api/auth/me", srv.base_url))
        .bearer_auth(&created_dev.token)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked_me.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn env_seeded_admin_locks_setup() {
    let srv = spawn_test_server(None, Some(("seedadmin", "seed-password-123"))).await;
    let client = reqwest::Client::new();

    let status: SetupStatusResponse = client
        .get(format!("{}/api/auth/setup-status", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!status.needs_setup);

    let login_res = client
        .post(format!("{}/api/auth/login", srv.base_url))
        .json(&LoginRequest {
            username: "seedadmin".to_owned(),
            password: "seed-password-123".to_owned(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(login_res.status(), StatusCode::OK);
}

#[tokio::test]
async fn delta_chunk_upload_dedup_commit_and_download() {
    let srv = spawn_test_server(None, None).await;
    let (client, token, workspace) = setup_and_login_client(&srv).await;

    let file_dir = tempdir().unwrap();
    let src_path = file_dir.path().join("scene.bin");
    let data: Vec<u8> = (0..(CHUNK_SIZE * 2 + 123_456))
        .map(|i| (i % 251) as u8)
        .collect();
    std::fs::write(&src_path, &data).unwrap();

    let manifest = chunk_file(&src_path).unwrap();
    assert_eq!(manifest.chunks.len(), 3);
    let hashes: Vec<String> = manifest.chunks.iter().map(|c| c.hash.clone()).collect();

    // 1. Check missing chunks -> all 3 missing.
    let check1: CheckChunksResponse = client
        .post(format!("{}/api/chunks/check", srv.base_url))
        .bearer_auth(&token)
        .json(&CheckChunksRequest {
            hashes: hashes.clone(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(check1.missing_hashes, hashes);

    // 2. Corrupt chunk payload must be rejected with 400.
    let corrupt_res = client
        .put(format!("{}/api/chunks/{}", srv.base_url, hashes[0]))
        .bearer_auth(&token)
        .body(b"corrupt-bytes".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(corrupt_res.status(), StatusCode::BAD_REQUEST);

    // 3. Upload first two chunks only, then verify delta check returns only chunk[2].
    for chunk in &manifest.chunks[0..2] {
        let start = chunk.offset as usize;
        let end = start + chunk.size as usize;
        let put_res = client
            .put(format!("{}/api/chunks/{}", srv.base_url, chunk.hash))
            .bearer_auth(&token)
            .body(data[start..end].to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(put_res.status(), StatusCode::CREATED);
    }

    let check2: CheckChunksResponse = client
        .post(format!("{}/api/chunks/check", srv.base_url))
        .bearer_auth(&token)
        .json(&CheckChunksRequest {
            hashes: hashes.clone(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(check2.missing_hashes, vec![hashes[2].clone()]);

    // 4. Upload remaining chunk; re-uploading an existing chunk returns 200 OK (dedup).
    let last = &manifest.chunks[2];
    let put_last = client
        .put(format!("{}/api/chunks/{}", srv.base_url, last.hash))
        .bearer_auth(&token)
        .body(data[last.offset as usize..last.offset as usize + last.size as usize].to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(put_last.status(), StatusCode::CREATED);

    let dedup_res = client
        .put(format!("{}/api/chunks/{}", srv.base_url, last.hash))
        .bearer_auth(&token)
        .body(data[last.offset as usize..last.offset as usize + last.size as usize].to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(dedup_res.status(), StatusCode::OK);

    // Verify content-addressed blob path on disk.
    let expected_blob = srv.data_dir.join(blob_relative_path(&hashes[0]).unwrap());
    assert!(expected_blob.is_file());

    // 5. Commit file and verify manifest + full download.
    let commit_res = client
        .post(format!(
            "{}/api/workspaces/{}/files/commit",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .json(&CommitFileRequest {
            path: SafeRelativePath::new("scenes/hero/scene.bin").unwrap(),
            size_bytes: manifest.total_size,
            content_hash: manifest.content_hash.clone(),
            chunk_hashes: hashes,
            base_revision: None,
            modified_at: Utc::now(),
            device_name: Some("desktop-a".to_owned()),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(commit_res.status(), StatusCode::OK);
    let committed: CommitFileResponse = commit_res.json().await.unwrap();
    assert_eq!(committed.entry.revision, 1);

    let ws_manifest: WorkspaceManifestResponse = client
        .get(format!(
            "{}/api/workspaces/{}/manifest",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // Auto-created parent folders ("scenes", "scenes/hero") + file entry.
    assert_eq!(ws_manifest.entries.len(), 3);

    let dl_res = client
        .get(format!(
            "{}/api/workspaces/{}/files/download?path=scenes/hero/scene.bin",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_res.status(), StatusCode::OK);
    let downloaded = dl_res.bytes().await.unwrap();
    assert_eq!(downloaded.as_ref(), data.as_slice());
}

#[tokio::test]
async fn conflict_detection_returns_409_with_conflict_details() {
    let srv = spawn_test_server(None, None).await;
    let (client, token, workspace) = setup_and_login_client(&srv).await;

    let v1 = b"version-one";
    let up1: CommitFileResponse = client
        .post(format!(
            "{}/api/workspaces/{}/files/upload?path=notes.txt",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .body(v1.to_vec())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up1.entry.revision, 1);

    let v2 = b"version-two-from-device-a";
    let up2: CommitFileResponse = client
        .post(format!(
            "{}/api/workspaces/{}/files/upload?path=notes.txt&base_revision=1&device_name=dev-a",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .body(v2.to_vec())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(up2.entry.revision, 2);

    // Device B attempts overwrite with stale base_revision=1 and different content.
    let v3 = b"conflicting-edit-from-device-b";
    let v3_hash = hash_bytes(v3);
    client
        .put(format!("{}/api/chunks/{}", srv.base_url, v3_hash))
        .bearer_auth(&token)
        .body(v3.to_vec())
        .send()
        .await
        .unwrap();

    let conflict_res = client
        .post(format!(
            "{}/api/workspaces/{}/files/commit",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .json(&CommitFileRequest {
            path: SafeRelativePath::new("notes.txt").unwrap(),
            size_bytes: v3.len() as u64,
            content_hash: v3_hash,
            chunk_hashes: vec![hash_bytes(v3)],
            base_revision: Some(1),
            modified_at: Utc::now(),
            device_name: Some("dev-b".to_owned()),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(conflict_res.status(), StatusCode::CONFLICT);
    let err_body: ApiErrorResponse = conflict_res.json().await.unwrap();
    assert_eq!(err_body.code, "CONFLICT");
    let details: ConflictDetails = serde_json::from_value(err_body.details.unwrap()).unwrap();
    assert_eq!(details.expected_base_revision, Some(1));
    assert_eq!(details.current_entry.revision, 2);
    assert_eq!(
        details.current_entry.content_hash.as_deref(),
        Some(hash_bytes(v2).as_str())
    );

    // Re-uploading the exact same content with stale base_revision succeeds idempotently.
    let idempotent_res = client
        .post(format!(
            "{}/api/workspaces/{}/files/commit",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .json(&CommitFileRequest {
            path: SafeRelativePath::new("notes.txt").unwrap(),
            size_bytes: v2.len() as u64,
            content_hash: hash_bytes(v2),
            chunk_hashes: vec![hash_bytes(v2)],
            base_revision: Some(1),
            modified_at: Utc::now(),
            device_name: Some("dev-a".to_owned()),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(idempotent_res.status(), StatusCode::OK);
}

#[tokio::test]
async fn folders_move_trash_restore_and_path_traversal_rejection() {
    let srv = spawn_test_server(None, None).await;
    let (client, token, workspace) = setup_and_login_client(&srv).await;

    let folder_res = client
        .post(format!(
            "{}/api/workspaces/{}/folders",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .json(&CreateFolderRequest {
            path: SafeRelativePath::new("art/brushes").unwrap(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(folder_res.status(), StatusCode::CREATED);

    let up_res = client
        .post(format!(
            "{}/api/workspaces/{}/files/upload?path=art/brushes/ink.txt",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .body(b"brush-data".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(up_res.status(), StatusCode::OK);

    // Move folder "art/brushes" -> "archive/brushes" and verify descendant moved too.
    let move_res = client
        .post(format!(
            "{}/api/workspaces/{}/entries/move",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .json(&MoveOrRenameRequest {
            from_path: SafeRelativePath::new("art/brushes").unwrap(),
            to_path: SafeRelativePath::new("archive/brushes").unwrap(),
            base_revision: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(move_res.status(), StatusCode::OK);

    let dl_moved = client
        .get(format!(
            "{}/api/workspaces/{}/files/download?path=archive/brushes/ink.txt",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_moved.status(), StatusCode::OK);
    assert_eq!(dl_moved.bytes().await.unwrap().as_ref(), b"brush-data");

    // Soft-delete folder -> file is gone from active downloads, then restore it.
    let trash_res = client
        .post(format!(
            "{}/api/workspaces/{}/entries/delete",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .json(&DeleteEntryRequest {
            path: SafeRelativePath::new("archive/brushes").unwrap(),
            base_revision: None,
            permanent: false,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(trash_res.status(), StatusCode::OK);

    let dl_trashed = client
        .get(format!(
            "{}/api/workspaces/{}/files/download?path=archive/brushes/ink.txt",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_trashed.status(), StatusCode::NOT_FOUND);

    let restore_res = client
        .post(format!(
            "{}/api/workspaces/{}/entries/restore",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .json(&RestoreEntryRequest {
            path: SafeRelativePath::new("archive/brushes").unwrap(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(restore_res.status(), StatusCode::OK);
    let restored: FileEntryDto = restore_res.json().await.unwrap();
    assert_eq!(restored.kind, EntryKind::Folder);
    assert!(restored.deleted_at.is_none());

    let dl_restored = client
        .get(format!(
            "{}/api/workspaces/{}/files/download?path=archive/brushes/ink.txt",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(dl_restored.status(), StatusCode::OK);

    // Path traversal must be rejected with 400 Bad Request.
    let traversal_res = client
        .post(format!(
            "{}/api/workspaces/{}/files/upload?path=../escape.txt",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .body(b"nope".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(traversal_res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn websocket_broadcasts_file_updates() {
    let srv = spawn_test_server(None, None).await;
    let (client, token, workspace) = setup_and_login_client(&srv).await;

    let ws_endpoint = format!(
        "{}/api/ws?workspace_id={}&token={}",
        srv.ws_url, workspace.id, token
    );
    let (mut ws_stream, _) = tokio_tungstenite::connect_async(&ws_endpoint)
        .await
        .unwrap();

    let up_res = client
        .post(format!(
            "{}/api/workspaces/{}/files/upload?path=live.txt",
            srv.base_url, workspace.id
        ))
        .bearer_auth(&token)
        .body(b"hello ws".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(up_res.status(), StatusCode::OK);

    let msg = tokio::time::timeout(Duration::from_secs(5), ws_stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    let text = match msg {
        WsMessage::Text(t) => t,
        other => panic!("expected text WS frame, got {other:?}"),
    };
    let event: SyncEvent = serde_json::from_str(&text).unwrap();
    match event {
        SyncEvent::FileUpdated {
            workspace_id,
            entry,
        } => {
            assert_eq!(workspace_id, workspace.id);
            assert_eq!(entry.path.as_str(), "live.txt");
            assert_eq!(entry.revision, 1);
        }
        other => panic!("expected FileUpdated event, got {other:?}"),
    }
}

#[tokio::test]
async fn static_ui_fallback_serves_spa_while_api_404_returns_json() {
    let ui_dir = tempdir().unwrap();
    std::fs::write(ui_dir.path().join("index.html"), b"<html>eggman-ui</html>").unwrap();
    std::fs::write(ui_dir.path().join("app.js"), b"console.log('eggman');").unwrap();

    let srv = spawn_test_server(Some(ui_dir.path().to_path_buf()), None).await;
    let client = reqwest::Client::new();

    let asset_res = client
        .get(format!("{}/app.js", srv.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(asset_res.status(), StatusCode::OK);
    assert_eq!(asset_res.text().await.unwrap(), "console.log('eggman');");

    let spa_res = client
        .get(format!("{}/drive/{}", srv.base_url, Uuid::new_v4()))
        .send()
        .await
        .unwrap();
    assert_eq!(spa_res.status(), StatusCode::OK);
    assert_eq!(spa_res.text().await.unwrap(), "<html>eggman-ui</html>");

    let missing_api = client
        .get(format!("{}/api/does-not-exist", srv.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_api.status(), StatusCode::NOT_FOUND);
    let err_json: ApiErrorResponse = missing_api.json().await.unwrap();
    assert_eq!(err_json.code, "NOT_FOUND");
}

#[tokio::test]
async fn delete_workspace_cascades_entries_and_cleans_unreferenced_blobs() {
    let srv = spawn_test_server(None, None).await;
    let (client, token, ws_one) = setup_and_login_client(&srv).await;

    // Create a second workspace to verify shared chunks stay intact while unique chunks are removed.
    let ws_two: WorkspaceDto = client
        .post(format!("{}/api/workspaces", srv.base_url))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "name": "Keep Workspace" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let unique_payload = b"only-in-ws-one".to_vec();
    let shared_payload = b"shared-across-workspaces".to_vec();
    let unique_hash = hash_bytes(&unique_payload);
    let shared_hash = hash_bytes(&shared_payload);

    // Upload unique + shared files to ws_one, and shared file to ws_two.
    for (ws_id, path, body) in [
        (ws_one.id, "unique.txt", unique_payload),
        (ws_one.id, "shared.txt", shared_payload.clone()),
        (ws_two.id, "shared.txt", shared_payload),
    ] {
        let res = client
            .post(format!(
                "{}/api/workspaces/{}/files/upload?path={}",
                srv.base_url, ws_id, path
            ))
            .bearer_auth(&token)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    // Delete ws_one.
    let del_res = client
        .delete(format!("{}/api/workspaces/{}", srv.base_url, ws_one.id))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(del_res.status(), StatusCode::NO_CONTENT);

    // Manifest for deleted workspace must return 404.
    let gone_manifest = client
        .get(format!(
            "{}/api/workspaces/{}/manifest",
            srv.base_url, ws_one.id
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(gone_manifest.status(), StatusCode::NOT_FOUND);

    // Unreferenced chunk from ws_one is removed, while deduplicated chunk in ws_two remains downloadable.
    let check_res: CheckChunksResponse = client
        .post(format!("{}/api/chunks/check", srv.base_url))
        .bearer_auth(&token)
        .json(&CheckChunksRequest {
            hashes: vec![unique_hash.clone(), shared_hash],
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(check_res.missing_hashes, vec![unique_hash]);

    let shared_dl = client
        .get(format!(
            "{}/api/workspaces/{}/files/download?path=shared.txt",
            srv.base_url, ws_two.id
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(shared_dl.status(), StatusCode::OK);
    assert_eq!(
        shared_dl.bytes().await.unwrap().as_ref(),
        b"shared-across-workspaces"
    );
}
