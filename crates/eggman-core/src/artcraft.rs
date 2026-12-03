use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use eggman_common::EGGMAN_TMP_PREFIX;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Errors raised by optional `ArtCraftBridge` integrations.
/// These must never disrupt core folder synchronization.
#[derive(Debug, Error)]
pub enum ArtCraftBridgeError {
    #[error("ArtCraft bridge unavailable: {0}")]
    Unavailable(String),

    #[error("ArtCraft command failed: {0}")]
    CommandFailed(String),

    #[error("ArtCraft I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Snapshot of an open project reported by an ArtCraft application channel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtCraftProject {
    pub app_name: String,
    pub project_path: PathBuf,
    #[serde(default)]
    pub is_dirty: bool,
}

/// User configuration for the optional ArtCraft autosave bridge.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArtCraftBridgeConfig {
    pub enabled: bool,
    pub autosave_interval_secs: u64,
    #[serde(default)]
    pub control_dir: Option<PathBuf>,
    #[serde(default = "default_cli_binaries")]
    pub cli_binaries: Vec<String>,
}

fn default_cli_binaries() -> Vec<String> {
    vec![
        "artcraft-cli".to_owned(),
        "photocraft".to_owned(),
        "cadcraft".to_owned(),
        "filmcraft".to_owned(),
        "lightcraft".to_owned(),
    ]
}

impl Default for ArtCraftBridgeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            autosave_interval_secs: 300,
            control_dir: None,
            cli_binaries: default_cli_binaries(),
        }
    }
}

/// Decoupled trait for interacting with running ArtCraft instances via
/// external CLI commands or user-space JSON control channels.
#[async_trait]
pub trait ArtCraftBridge: Send + Sync {
    fn name(&self) -> &'static str;

    /// Returns currently open ArtCraft projects, or an empty list if none are active.
    async fn poll_open_projects(&self) -> Result<Vec<ArtCraftProject>, ArtCraftBridgeError>;

    /// Requests a clean save of `project` so updated bytes are flushed cleanly to disk.
    async fn trigger_clean_save(&self, project: &ArtCraftProject)
        -> Result<(), ArtCraftBridgeError>;
}

#[derive(Debug, Serialize)]
struct SaveRequestPayload<'a> {
    action: &'static str,
    app_name: &'a str,
    project_path: &'a Path,
    requested_at: String,
}

/// Default user-space JSON control channel + external CLI bridge.
/// Never touches or modifies external application installation directories.
#[derive(Debug, Clone)]
pub struct DefaultArtCraftBridge {
    control_dir: PathBuf,
    cli_binaries: Vec<String>,
}

impl DefaultArtCraftBridge {
    /// Creates a bridge using `config.control_dir` if set, or a user-space
    /// runtime/config directory (`$XDG_RUNTIME_DIR/artcraft-bridge` or
    /// `$HOME/.config/eggman-sync/artcraft-bridge`).
    pub fn from_config(config: &ArtCraftBridgeConfig) -> Self {
        let control_dir = config
            .control_dir
            .clone()
            .unwrap_or_else(default_control_dir);
        Self {
            control_dir,
            cli_binaries: config.cli_binaries.clone(),
        }
    }

    pub fn control_dir(&self) -> &Path {
        &self.control_dir
    }

    async fn try_cli_save(&self, project: &ArtCraftProject) -> Result<bool, ArtCraftBridgeError> {
        if self.cli_binaries.is_empty() {
            return Ok(false);
        }

        let app_lower = project.app_name.trim().to_ascii_lowercase();
        let mut candidates: Vec<&str> = Vec::new();
        for bin in &self.cli_binaries {
            if bin.eq_ignore_ascii_case(&app_lower) {
                candidates.insert(0, bin.as_str());
            } else {
                candidates.push(bin.as_str());
            }
        }

        for bin in candidates {
            if bin.contains('/') || bin.contains('\\') {
                continue;
            }
            let cmd_fut = tokio::process::Command::new(bin)
                .arg("--save-project")
                .arg(&project.project_path)
                .output();

            match tokio::time::timeout(Duration::from_secs(5), cmd_fut).await {
                Ok(Ok(output)) if output.status.success() => return Ok(true),
                Ok(Ok(output)) => {
                    let stderr = String::from_utf8_lossy(&output.stderr);
                    tracing::debug!(
                        bin = %bin,
                        status = %output.status,
                        stderr = %stderr.trim(),
                        "ArtCraft CLI save command returned non-zero"
                    );
                }
                Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Ok(Err(err)) => {
                    tracing::debug!(bin = %bin, error = %err, "ArtCraft CLI invocation failed");
                }
                Err(_) => {
                    tracing::debug!(bin = %bin, "ArtCraft CLI save command timed out");
                }
            }
        }

        Ok(false)
    }
}

fn default_control_dir() -> PathBuf {
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime.trim().is_empty() {
            return PathBuf::from(runtime).join("artcraft-bridge");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".config")
                .join("eggman-sync")
                .join("artcraft-bridge");
        }
    }
    std::env::temp_dir().join("artcraft-bridge")
}

#[async_trait]
impl ArtCraftBridge for DefaultArtCraftBridge {
    fn name(&self) -> &'static str {
        "default-cli-json-bridge"
    }

    async fn poll_open_projects(&self) -> Result<Vec<ArtCraftProject>, ArtCraftBridgeError> {
        let dir = self.control_dir.clone();
        tokio::task::spawn_blocking(move || {
            if !dir.is_dir() {
                return Ok(Vec::new());
            }

            let mut projects = Vec::new();
            for entry in std::fs::read_dir(&dir)? {
                let entry = entry?;
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if !name.ends_with(".status.json") {
                    continue;
                }

                let raw = match std::fs::read(&path) {
                    Ok(b) => b,
                    Err(err) => {
                        tracing::debug!(path = %path.display(), error = %err, "ignoring unreadable ArtCraft status file");
                        continue;
                    }
                };

                if let Ok(single) = serde_json::from_slice::<ArtCraftProject>(&raw) {
                    projects.push(single);
                } else if let Ok(many) = serde_json::from_slice::<Vec<ArtCraftProject>>(&raw) {
                    projects.extend(many);
                }
            }

            Ok(projects)
        })
        .await
        .map_err(|err| ArtCraftBridgeError::CommandFailed(format!("poll task failed: {err}")))?
    }

    async fn trigger_clean_save(
        &self,
        project: &ArtCraftProject,
    ) -> Result<(), ArtCraftBridgeError> {
        // 1. Try external CLI on PATH if available.
        if self.try_cli_save(project).await? {
            return Ok(());
        }

        // 2. Otherwise, if the user-space JSON control directory exists, atomically
        //    write a save-request file for the running app's channel listener.
        if !self.control_dir.is_dir() {
            return Err(ArtCraftBridgeError::Unavailable(
                "no ArtCraft CLI or JSON control channel active".to_owned(),
            ));
        }

        let control_dir = self.control_dir.clone();
        let app_slug: String = project
            .app_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' })
            .collect();
        let slug = if app_slug.trim_matches('-').is_empty() {
            "artcraft".to_owned()
        } else {
            app_slug.trim_matches('-').to_owned()
        };

        let payload = serde_json::to_vec_pretty(&SaveRequestPayload {
            action: "clean_save",
            app_name: &project.app_name,
            project_path: &project.project_path,
            requested_at: Utc::now().to_rfc3339(),
        })
        .map_err(|err| ArtCraftBridgeError::CommandFailed(err.to_string()))?;

        tokio::task::spawn_blocking(move || {
            let tmp = control_dir.join(format!("{EGGMAN_TMP_PREFIX}{}", Uuid::new_v4()));
            let target = control_dir.join(format!("{slug}.save-request.json"));

            let write_res = (|| -> Result<(), std::io::Error> {
                let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
                f.write_all(&payload)?;
                f.flush()?;
                f.sync_all()?;
                Ok(())
            })();

            if let Err(err) = write_res {
                let _ = std::fs::remove_file(&tmp);
                return Err(ArtCraftBridgeError::Io(err));
            }

            if let Err(err) = std::fs::rename(&tmp, &target) {
                let _ = std::fs::remove_file(&tmp);
                return Err(ArtCraftBridgeError::Io(err));
            }
            Ok(())
        })
        .await
        .map_err(|err| ArtCraftBridgeError::CommandFailed(format!("save-request task failed: {err}")))?
    }
}

/// Runs one autosave cycle across `tracked_roots`, catching and debug-logging any
/// bridge errors so core file syncing is never interrupted.
pub async fn run_artcraft_autosave_tick(
    bridge: &dyn ArtCraftBridge,
    tracked_roots: &[PathBuf],
) -> usize {
    let projects = match bridge.poll_open_projects().await {
        Ok(list) => list,
        Err(err) => {
            tracing::debug!(bridge = bridge.name(), error = %err, "ArtCraft poll skipped");
            return 0;
        }
    };

    let canonical_roots: Vec<PathBuf> = tracked_roots
        .iter()
        .map(|r| std::fs::canonicalize(r).unwrap_or_else(|_| r.clone()))
        .collect();

    let mut saved_count = 0usize;
    for project in projects {
        if !project.is_dirty {
            continue;
        }

        let canonical_proj = std::fs::canonicalize(&project.project_path)
            .unwrap_or_else(|_| project.project_path.clone());
        let inside_tracked = canonical_roots
            .iter()
            .any(|root| canonical_proj.starts_with(root));
        if !inside_tracked {
            continue;
        }

        match bridge.trigger_clean_save(&project).await {
            Ok(()) => {
                saved_count += 1;
                tracing::debug!(
                    app = %project.app_name,
                    path = %project.project_path.display(),
                    "triggered ArtCraft clean save"
                );
            }
            Err(err) => {
                tracing::debug!(
                    app = %project.app_name,
                    path = %project.project_path.display(),
                    error = %err,
                    "ArtCraft clean save skipped"
                );
            }
        }
    }

    saved_count
}
