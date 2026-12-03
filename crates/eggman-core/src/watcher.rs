use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use eggman_common::{sanitize_relative_path, should_ignore_path};
use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{new_debouncer, DebounceEventResult, Debouncer, RecommendedCache};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::error::CoreError;

/// Default filesystem event debounce window (2 seconds).
pub const DEFAULT_DEBOUNCE_WINDOW: Duration = Duration::from_secs(2);

/// Debounced batch of changed/deleted relative paths for a tracked folder.
#[derive(Debug, Clone)]
pub struct WatchEvent {
    pub folder_id: Uuid,
    pub rel_paths: Vec<String>,
}

#[derive(Debug, Clone)]
struct WatchedFolderMeta {
    folder_id: Uuid,
    root: PathBuf,
    ignore_patterns: Vec<String>,
}

/// Manages `notify-debouncer-full` watches across all tracked local folders.
pub struct FolderWatcher {
    debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
    roots: Arc<RwLock<HashMap<Uuid, WatchedFolderMeta>>>,
}

impl FolderWatcher {
    /// Starts a new debounced watcher sending filtered `WatchEvent` batches to `tx`.
    pub fn start(
        debounce_window: Duration,
        tx: mpsc::UnboundedSender<WatchEvent>,
    ) -> Result<Self, CoreError> {
        let roots: Arc<RwLock<HashMap<Uuid, WatchedFolderMeta>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let roots_ref = Arc::clone(&roots);

        let debouncer = new_debouncer(
            debounce_window,
            None,
            move |result: DebounceEventResult| match result {
                Ok(events) => {
                    let snapshot: Vec<WatchedFolderMeta> = match roots_ref.read() {
                        Ok(guard) => guard.values().cloned().collect(),
                        Err(err) => {
                            tracing::error!(error = %err, "watcher roots lock poisoned");
                            return;
                        }
                    };

                    let mut grouped: HashMap<Uuid, HashSet<String>> = HashMap::new();
                    for ev in events {
                        for abs_path in &ev.paths {
                            for meta in &snapshot {
                                if let Some(rel) = relative_if_inside(&meta.root, abs_path) {
                                    if should_ignore_path(&rel, &meta.ignore_patterns) {
                                        continue;
                                    }
                                    grouped
                                        .entry(meta.folder_id)
                                        .or_default()
                                        .insert(rel);
                                }
                            }
                        }
                    }

                    for (folder_id, set) in grouped {
                        if !set.is_empty() {
                            let mut rel_paths: Vec<String> = set.into_iter().collect();
                            rel_paths.sort();
                            let _ = tx.send(WatchEvent {
                                folder_id,
                                rel_paths,
                            });
                        }
                    }
                }
                Err(errors) => {
                    for err in errors {
                        tracing::warn!(error = %err, "filesystem watcher error");
                    }
                }
            },
        )
        .map_err(|err| CoreError::Watcher(format!("failed to start file watcher: {err}")))?;

        Ok(Self { debouncer, roots })
    }

    /// Registers `root_path` for recursive watching.
    pub fn watch_folder(
        &mut self,
        folder_id: Uuid,
        root_path: PathBuf,
        ignore_patterns: Vec<String>,
    ) -> Result<(), CoreError> {
        let canonical = std::fs::canonicalize(&root_path).unwrap_or(root_path);

        self.debouncer
            .watch(&canonical, RecursiveMode::Recursive)
            .map_err(|err| {
                CoreError::Watcher(format!(
                    "failed to watch '{}': {err}",
                    canonical.display()
                ))
            })?;

        if let Ok(mut guard) = self.roots.write() {
            guard.insert(
                folder_id,
                WatchedFolderMeta {
                    folder_id,
                    root: canonical,
                    ignore_patterns,
                },
            );
        }

        Ok(())
    }

    /// Stops watching a previously registered folder.
    pub fn unwatch_folder(&mut self, folder_id: Uuid) -> Result<(), CoreError> {
        let removed = if let Ok(mut guard) = self.roots.write() {
            guard.remove(&folder_id)
        } else {
            None
        };

        if let Some(meta) = removed {
            if let Err(err) = self.debouncer.unwatch(&meta.root) {
                tracing::debug!(
                    folder_id = %folder_id,
                    error = %err,
                    "unwatch returned non-fatal error"
                );
            }
        }

        Ok(())
    }
}

fn relative_if_inside(root: &Path, abs_path: &Path) -> Option<String> {
    let rel = abs_path.strip_prefix(root).ok()?;
    if rel.as_os_str().is_empty() {
        return None;
    }
    let rel_str = rel.to_str()?;
    sanitize_relative_path(rel_str).ok()
}
