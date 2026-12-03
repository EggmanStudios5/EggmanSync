use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;

use bytes::Bytes;
use eggman_common::{
    blob_relative_path, hash_bytes, validate_blake3_hash, CHUNK_SIZE, EGGMAN_TMP_PREFIX,
};
use uuid::Uuid;

use crate::error::ServerError;

/// Content-addressed local filesystem store for 1 MiB BLAKE3 chunks.
#[derive(Debug, Clone)]
pub struct BlobStore {
    root_dir: PathBuf,
}

impl BlobStore {
    /// Initializes the blob store rooted at `root_dir`, creating `<root_dir>/blobs`.
    pub fn new(root_dir: PathBuf) -> Result<Self, ServerError> {
        std::fs::create_dir_all(root_dir.join("blobs"))?;
        Ok(Self { root_dir })
    }

    fn path_for(&self, hash: &str) -> Result<PathBuf, ServerError> {
        let rel = blob_relative_path(hash)?;
        Ok(self.root_dir.join(rel))
    }

    /// Returns `true` if the chunk blob for `hash` exists on disk.
    pub async fn exists(&self, hash: &str) -> Result<bool, ServerError> {
        let path = self.path_for(hash)?;
        tokio::task::spawn_blocking(move || match std::fs::metadata(&path) {
            Ok(meta) => Ok(meta.is_file()),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
            Err(err) => Err(ServerError::Io(err)),
        })
        .await
        .map_err(|err| ServerError::Internal(format!("blob exists task failed: {err}")))?
    }

    /// Returns the stored byte size of `hash` if present, or `None` if absent.
    pub async fn chunk_size(&self, hash: &str) -> Result<Option<u64>, ServerError> {
        let path = self.path_for(hash)?;
        tokio::task::spawn_blocking(move || match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => Ok(Some(meta.len())),
            Ok(_) => Ok(None),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(ServerError::Io(err)),
        })
        .await
        .map_err(|err| ServerError::Internal(format!("blob metadata task failed: {err}")))?
    }

    /// Validates `data` against `expected_hash` and atomically writes the chunk
    /// if it is not already stored. Returns `true` if newly written, `false` if deduplicated.
    pub async fn put_chunk(&self, expected_hash: &str, data: Bytes) -> Result<bool, ServerError> {
        validate_blake3_hash(expected_hash)?;
        if data.len() > CHUNK_SIZE {
            return Err(ServerError::PayloadTooLarge(format!(
                "chunk size {} exceeds maximum of {CHUNK_SIZE} bytes",
                data.len()
            )));
        }

        let actual_hash = hash_bytes(&data);
        if actual_hash != expected_hash {
            return Err(ServerError::bad_request(
                "HASH_MISMATCH",
                format!("chunk hash mismatch: expected {expected_hash}, got {actual_hash}"),
            ));
        }

        let target_path = self.path_for(expected_hash)?;
        tokio::task::spawn_blocking(move || {
            if target_path.is_file() {
                return Ok(false);
            }

            let parent = target_path.parent().ok_or_else(|| {
                ServerError::Internal("blob path missing parent directory".to_owned())
            })?;
            std::fs::create_dir_all(parent)?;

            let tmp_path = parent.join(format!("{EGGMAN_TMP_PREFIX}{}", Uuid::new_v4()));
            let write_res = (|| -> Result<(), ServerError> {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&tmp_path)?;
                file.write_all(&data)?;
                file.flush()?;
                file.sync_all()?;
                Ok(())
            })();

            if let Err(err) = write_res {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err);
            }

            if let Err(err) = std::fs::rename(&tmp_path, &target_path) {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(ServerError::Io(err));
            }

            Ok(true)
        })
        .await
        .map_err(|err| ServerError::Internal(format!("blob write task failed: {err}")))?
    }

    /// Reads the raw chunk bytes for `hash` from disk.
    pub async fn get_chunk(&self, hash: &str) -> Result<Vec<u8>, ServerError> {
        let path = self.path_for(hash)?;
        let hash_owned = hash.to_owned();
        tokio::task::spawn_blocking(move || match std::fs::read(&path) {
            Ok(bytes) => Ok(bytes),
            Err(err) if err.kind() == ErrorKind::NotFound => {
                Err(ServerError::NotFound(format!("chunk '{hash_owned}' not found")))
            }
            Err(err) => Err(ServerError::Io(err)),
        })
        .await
        .map_err(|err| ServerError::Internal(format!("blob read task failed: {err}")))?
    }

    /// Removes the stored chunk blob for `hash` from disk if it exists.
    pub async fn delete_chunk(&self, hash: &str) -> Result<bool, ServerError> {
        let path = self.path_for(hash)?;
        tokio::task::spawn_blocking(move || match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
            Err(err) => Err(ServerError::Io(err)),
        })
        .await
        .map_err(|err| ServerError::Internal(format!("blob delete task failed: {err}")))?
    }
}
