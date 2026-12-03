#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod chunking;
pub mod config;
pub mod conflict;
pub mod error;
pub mod path;
pub mod protocol;

pub use chunking::{
    atomic_reassemble_file, blob_relative_path, chunk_file, chunk_reader, hash_bytes,
    read_chunk_at, reassemble_to_writer, validate_blake3_hash, BLAKE3_HEX_LEN, CHUNK_SIZE,
    ChunkMeta, FileChunkManifest,
};
pub use config::{FolderSyncConfig, FOLDER_CONFIG_FILENAME};
pub use conflict::{
    conflict_file_path, is_conflict_filename, parse_conflict_filename, sanitize_device_name,
    ParsedConflict,
};
pub use error::{ApiErrorResponse, CommonError};
pub use path::{
    matches_glob, matches_ignore_pattern, resolve_within_root, sanitize_relative_path,
    should_ignore_path, SafeRelativePath, DEFAULT_IGNORE_PATTERNS, EGGMAN_TMP_PREFIX,
};
pub use protocol::*;
