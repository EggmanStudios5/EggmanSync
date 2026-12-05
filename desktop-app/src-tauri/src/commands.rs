use std::path::PathBuf;

use eggman_core::{
    ArtCraftBridgeConfig, ConflictRecord, DaemonStatusSnapshot, PendingOp, TrackedFolder,
};
use tauri::{AppHandle, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

use crate::state::DesktopAppState;

#[tauri::command]
pub async fn get_daemon_status(
    state: State<'_, DesktopAppState>,
) -> Result<DaemonStatusSnapshot, String> {
    Ok(state.daemon.status())
}

#[tauri::command]
pub async fn pick_local_folder(app: AppHandle) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Select folder to sync with Eggman Sync")
        .pick_folder(move |folder_opt| {
            let resolved = folder_opt
                .and_then(|fp| fp.into_path().ok())
                .map(|p| p.to_string_lossy().into_owned());
            let _ = tx.send(resolved);
        });

    rx.await
        .map_err(|err| format!("folder dialog failed: {err}"))
}

#[tauri::command]
pub async fn add_sync_folder(
    state: State<'_, DesktopAppState>,
    local_path: String,
    workspace_id: String,
    server_url: String,
    ignore_patterns: Option<Vec<String>>,
) -> Result<TrackedFolder, String> {
    let ws_uuid =
        Uuid::parse_str(workspace_id.trim()).map_err(|err| format!("invalid workspace_id: {err}"))?;
    let path = PathBuf::from(local_path.trim());
    state
        .daemon
        .add_folder(path, ws_uuid, server_url, ignore_patterns.unwrap_or_default())
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn remove_sync_folder(
    state: State<'_, DesktopAppState>,
    folder_id: String,
) -> Result<(), String> {
    let fid =
        Uuid::parse_str(folder_id.trim()).map_err(|err| format!("invalid folder_id: {err}"))?;
    state
        .daemon
        .remove_folder(fid)
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn set_sync_paused(
    state: State<'_, DesktopAppState>,
    paused: bool,
) -> Result<DaemonStatusSnapshot, String> {
    if paused {
        state.daemon.pause();
    } else {
        state.daemon.resume();
    }
    state.sync_tray_pause_label(paused);
    Ok(state.daemon.status())
}

#[tauri::command]
pub async fn trigger_sync_now(state: State<'_, DesktopAppState>) -> Result<(), String> {
    state
        .daemon
        .trigger_sync_now()
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn get_sync_queue(state: State<'_, DesktopAppState>) -> Result<Vec<PendingOp>, String> {
    state
        .daemon
        .list_pending_ops()
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn get_local_conflicts(
    state: State<'_, DesktopAppState>,
    include_resolved: Option<bool>,
) -> Result<Vec<ConflictRecord>, String> {
    state
        .daemon
        .list_conflicts(include_resolved.unwrap_or(false))
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn resolve_local_conflict(
    state: State<'_, DesktopAppState>,
    conflict_id: String,
) -> Result<(), String> {
    let cid =
        Uuid::parse_str(conflict_id.trim()).map_err(|err| format!("invalid conflict_id: {err}"))?;
    state
        .daemon
        .resolve_conflict(cid)
        .await
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn get_autostart_enabled(app: AppHandle) -> Result<bool, String> {
    app.autolaunch()
        .is_enabled()
        .map_err(|err| format!("failed to query autostart state: {err}"))
}

#[tauri::command]
pub async fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let manager = app.autolaunch();
    if enabled {
        manager
            .enable()
            .map_err(|err| format!("failed to enable autostart: {err}"))?;
    } else {
        manager
            .disable()
            .map_err(|err| format!("failed to disable autostart: {err}"))?;
    }
    manager
        .is_enabled()
        .map_err(|err| format!("failed to query autostart state: {err}"))
}

#[tauri::command]
pub async fn set_artcraft_config(
    state: State<'_, DesktopAppState>,
    config: ArtCraftBridgeConfig,
) -> Result<DaemonStatusSnapshot, String> {
    state.daemon.set_artcraft_config(config.clone());

    let snapshot = {
        let mut guard = state
            .settings
            .write()
            .map_err(|_| "settings lock poisoned".to_owned())?;
        guard.artcraft_config = config;
        guard.clone()
    };
    snapshot.save_atomic(&state.data_dir)?;
    Ok(state.daemon.status())
}

#[tauri::command]
pub async fn set_daemon_auth_token(
    state: State<'_, DesktopAppState>,
    token: String,
) -> Result<(), String> {
    let clean = token.trim().to_owned();
    state.daemon.set_auth_token(clean.clone());
    if clean.is_empty() {
        state.daemon.pause();
        state.sync_tray_pause_label(true);
    } else {
        state.daemon.resume();
        state.sync_tray_pause_label(false);
    }

    let snapshot = {
        let mut guard = state
            .settings
            .write()
            .map_err(|_| "settings lock poisoned".to_owned())?;
        guard.auth_token = if clean.is_empty() { None } else { Some(clean) };
        guard.clone()
    };
    snapshot.save_atomic(&state.data_dir)?;
    Ok(())
}
