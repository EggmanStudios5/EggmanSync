#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod artcraft;
pub mod client;
pub mod daemon;
pub mod engine;
pub mod error;
pub mod stability;
pub mod state_db;
pub mod watcher;

pub use artcraft::{
    run_artcraft_autosave_tick, ArtCraftBridge, ArtCraftBridgeConfig, ArtCraftBridgeError,
    ArtCraftProject, DefaultArtCraftBridge,
};
pub use client::SyncApiClient;
pub use daemon::{DaemonConnectionState, DaemonOptions, DaemonStatusSnapshot, SyncDaemon};
pub use engine::{SyncEngine, SyncEngineConfig, SyncStats};
pub use error::CoreError;
pub use stability::{
    snapshot_file, wait_for_stable_file, FileSnapshot, DEFAULT_STABILITY_ATTEMPTS,
    DEFAULT_STABILITY_DELAY,
};
pub use state_db::{
    ConflictRecord, PendingOp, PendingOpKind, StateDb, SyncedEntry, TrackedFolder,
};
pub use watcher::{FolderWatcher, WatchEvent, DEFAULT_DEBOUNCE_WINDOW};
