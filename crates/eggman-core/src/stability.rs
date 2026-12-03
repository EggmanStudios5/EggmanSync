use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use crate::error::CoreError;

/// Default re-check interval before hashing or uploading a modified file.
pub const DEFAULT_STABILITY_DELAY: Duration = Duration::from_millis(300);

/// Default number of stability re-checks before deferring an actively-written file.
pub const DEFAULT_STABILITY_ATTEMPTS: usize = 3;

/// Size and modification timestamp snapshot used for stability & change detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSnapshot {
    pub size_bytes: u64,
    pub mtime_secs: i64,
    pub mtime_nanos: u32,
}

/// Captures size and modification timestamp via `symlink_metadata` (rejects symlinks).
pub fn snapshot_file(path: &Path) -> Result<FileSnapshot, CoreError> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(CoreError::Common(eggman_common::CommonError::PathEscape {
            path: path.to_string_lossy().into_owned(),
        }));
    }
    if !meta.is_file() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path is not a regular file",
        )));
    }

    let modified = meta.modified()?;
    let (mtime_secs, mtime_nanos) = match modified.duration_since(UNIX_EPOCH) {
        Ok(dur) => (
            i64::try_from(dur.as_secs()).unwrap_or(i64::MAX),
            dur.subsec_nanos(),
        ),
        Err(before_epoch) => {
            let dur = before_epoch.duration();
            let secs = i64::try_from(dur.as_secs()).unwrap_or(0);
            (-secs, dur.subsec_nanos())
        }
    };

    Ok(FileSnapshot {
        size_bytes: meta.len(),
        mtime_secs,
        mtime_nanos,
    })
}

/// Verifies that `path` is not mid-write by checking that its size and mtime remain
/// unchanged across `delay` and that the file can be opened and read cleanly.
pub async fn wait_for_stable_file(
    path: &Path,
    delay: Duration,
    max_attempts: usize,
) -> Result<FileSnapshot, CoreError> {
    let attempts = max_attempts.max(1);
    for _ in 0..attempts {
        let first = snapshot_file(path)?;
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let second = snapshot_file(path)?;
        if first == second && verify_readable(path, second.size_bytes).is_ok() {
            return Ok(second);
        }
    }

    Err(CoreError::UnstableFile {
        path: path.to_string_lossy().into_owned(),
    })
}

fn verify_readable(path: &Path, size_bytes: u64) -> Result<(), CoreError> {
    let mut file = File::open(path)?;
    if size_bytes > 0 {
        let mut probe = [0u8; 1];
        let _ = file.read(&mut probe)?;
    }
    Ok(())
}
