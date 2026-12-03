use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::RwLock;

use eggman_common::EGGMAN_TMP_PREFIX;
use eggman_core::{ArtCraftBridgeConfig, SyncDaemon};
use serde::{Deserialize, Serialize};
use tauri::menu::MenuItem;
use tauri::Wry;
use uuid::Uuid;

const SETTINGS_FILENAME: &str = "desktop_settings.json";

/// Persisted user configuration for the Eggman Sync desktop application.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DesktopSettings {
    pub device_name: String,
    #[serde(default)]
    pub auth_token: Option<String>,
    #[serde(default)]
    pub artcraft_config: ArtCraftBridgeConfig,
}

impl Default for DesktopSettings {
    fn default() -> Self {
        Self {
            device_name: default_device_name(),
            auth_token: None,
            artcraft_config: ArtCraftBridgeConfig::default(),
        }
    }
}

impl DesktopSettings {
    /// Loads `desktop_settings.json` from `dir`, falling back to defaults if missing or invalid.
    pub fn load_or_default(dir: &Path) -> Self {
        let path = dir.join(SETTINGS_FILENAME);
        let Ok(bytes) = std::fs::read(&path) else {
            return Self::default();
        };
        serde_json::from_slice::<Self>(&bytes).unwrap_or_default()
    }

    /// Atomically writes `desktop_settings.json` inside `dir` via a temp file + `sync_all()`.
    pub fn save_atomic(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
        let mut payload = serde_json::to_vec_pretty(self).map_err(|err| err.to_string())?;
        payload.push(b'\n');

        let tmp_path = dir.join(format!("{EGGMAN_TMP_PREFIX}{}", Uuid::new_v4()));
        let write_res = (|| -> Result<(), std::io::Error> {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(&tmp_path)?;
            file.write_all(&payload)?;
            file.flush()?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(err) = write_res {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err.to_string());
        }

        let target = dir.join(SETTINGS_FILENAME);
        if let Err(err) = std::fs::rename(&tmp_path, &target) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err.to_string());
        }

        Ok(())
    }
}

fn default_device_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "eggman-desktop".to_owned())
}

/// Shared Tauri managed state wrapping the embedded `SyncDaemon` and tray handle.
pub struct DesktopAppState {
    pub daemon: SyncDaemon,
    pub data_dir: PathBuf,
    pub settings: RwLock<DesktopSettings>,
    pub tray_pause_item: RwLock<Option<MenuItem<Wry>>>,
    pub tray_available: AtomicBool,
}

impl DesktopAppState {
    pub fn sync_tray_pause_label(&self, paused: bool) {
        if let Ok(guard) = self.tray_pause_item.read() {
            if let Some(item) = guard.as_ref() {
                let label = if paused { "Resume Sync" } else { "Pause Sync" };
                let _ = item.set_text(label);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn desktop_settings_save_and_load_round_trip() {
        let dir = tempdir().unwrap();
        let initial = DesktopSettings::load_or_default(dir.path());
        assert!(initial.auth_token.is_none());
        assert!(!initial.artcraft_config.enabled);

        let updated = DesktopSettings {
            device_name: "studio-linux".to_owned(),
            auth_token: Some("egm_secret_token".to_owned()),
            artcraft_config: ArtCraftBridgeConfig {
                enabled: true,
                autosave_interval_secs: 120,
                control_dir: None,
                cli_binaries: vec!["photocraft".to_owned()],
            },
        };
        updated.save_atomic(dir.path()).unwrap();

        let reloaded = DesktopSettings::load_or_default(dir.path());
        assert_eq!(reloaded, updated);
    }
}
