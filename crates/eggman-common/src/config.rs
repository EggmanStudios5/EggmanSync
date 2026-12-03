use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::CommonError;
use crate::path::{DEFAULT_IGNORE_PATTERNS, EGGMAN_TMP_PREFIX};

/// Filename placed inside a local directory to track it with Eggman Sync.
pub const FOLDER_CONFIG_FILENAME: &str = ".eggmansync";

/// JSON configuration stored in `<synced_dir>/.eggmansync`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FolderSyncConfig {
    pub workspace_id: Uuid,
    pub server_url: String,
    #[serde(default)]
    pub ignore_patterns: Vec<String>,
}

impl FolderSyncConfig {
    /// Creates a new configuration with validated fields.
    pub fn new(
        workspace_id: Uuid,
        server_url: impl Into<String>,
        ignore_patterns: Vec<String>,
    ) -> Result<Self, CommonError> {
        let cfg = Self {
            workspace_id,
            server_url: server_url.into(),
            ignore_patterns,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    /// Validates that `server_url` is a well-formed `http://` or `https://` base URL
    /// and that custom ignore patterns are non-empty.
    pub fn validate(&self) -> Result<(), CommonError> {
        let trimmed = self.server_url.trim();
        let rest = if let Some(r) = trimmed.strip_prefix("https://") {
            r
        } else if let Some(r) = trimmed.strip_prefix("http://") {
            r
        } else {
            return Err(CommonError::InvalidConfig(
                "server_url must start with http:// or https://".to_owned(),
            ));
        };

        let host_part = rest.split('/').next().unwrap_or("");
        if host_part.is_empty() || host_part.chars().any(char::is_whitespace) {
            return Err(CommonError::InvalidConfig(
                "server_url must contain a valid host".to_owned(),
            ));
        }

        if trimmed.chars().any(char::is_whitespace) {
            return Err(CommonError::InvalidConfig(
                "server_url cannot contain whitespace".to_owned(),
            ));
        }

        for pat in &self.ignore_patterns {
            if pat.trim().is_empty() {
                return Err(CommonError::InvalidConfig(
                    "ignore_patterns cannot contain empty entries".to_owned(),
                ));
            }
        }

        Ok(())
    }

    /// Loads and validates `.eggmansync` from `dir`.
    pub fn load_from_dir(dir: &Path) -> Result<Self, CommonError> {
        let path = dir.join(FOLDER_CONFIG_FILENAME);
        let bytes = std::fs::read(&path)?;
        let cfg: Self = serde_json::from_slice(&bytes).map_err(|err| {
            CommonError::InvalidConfig(format!(
                "failed to parse {}: {err}",
                path.display()
            ))
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Atomically writes `.eggmansync` inside `dir` via a temporary file + `sync_all()`.
    pub fn save_to_dir(&self, dir: &Path) -> Result<(), CommonError> {
        self.validate()?;
        std::fs::create_dir_all(dir)?;

        let mut payload = serde_json::to_vec_pretty(self).map_err(|err| {
            CommonError::InvalidConfig(format!("failed to serialize folder config: {err}"))
        })?;
        payload.push(b'\n');

        let tmp_path = dir.join(format!("{EGGMAN_TMP_PREFIX}{}", Uuid::new_v4()));
        let write_res = (|| -> Result<(), CommonError> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            file.write_all(&payload)?;
            file.flush()?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(err) = write_res {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err);
        }

        let target_path = dir.join(FOLDER_CONFIG_FILENAME);
        if let Err(err) = std::fs::rename(&tmp_path, &target_path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(CommonError::Io(err));
        }

        Ok(())
    }

    /// Returns the combined list of built-in default ignore patterns and custom patterns.
    pub fn effective_ignore_patterns(&self) -> Vec<String> {
        let mut out: Vec<String> = DEFAULT_IGNORE_PATTERNS
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        for pat in &self.ignore_patterns {
            if !out.contains(pat) {
                out.push(pat.clone());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn config_save_load_round_trip_and_effective_ignores() {
        let dir = tempdir().unwrap();
        let workspace_id = Uuid::new_v4();
        let cfg = FolderSyncConfig::new(
            workspace_id,
            "https://sync.example.com:8443",
            vec!["renders/**".to_owned(), "*.tmp".to_owned()],
        )
        .unwrap();

        cfg.save_to_dir(dir.path()).unwrap();
        let loaded = FolderSyncConfig::load_from_dir(dir.path()).unwrap();
        assert_eq!(loaded, cfg);

        let effective = loaded.effective_ignore_patterns();
        assert!(effective.contains(&"renders/**".to_owned()));
        assert!(effective.contains(&".git/**".to_owned()));
        assert_eq!(
            effective.iter().filter(|p| p.as_str() == "*.tmp").count(),
            1
        );
    }

    #[test]
    fn config_rejects_invalid_server_urls_and_empty_patterns() {
        let ws = Uuid::new_v4();
        assert!(FolderSyncConfig::new(ws, "ftp://example.com", vec![]).is_err());
        assert!(FolderSyncConfig::new(ws, "https://", vec![]).is_err());
        assert!(FolderSyncConfig::new(ws, "http://host with space", vec![]).is_err());
        assert!(FolderSyncConfig::new(ws, "http://localhost:8080", vec!["  ".to_owned()]).is_err());
    }
}
