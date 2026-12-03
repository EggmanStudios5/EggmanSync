use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::CommonError;
use crate::path::EGGMAN_TMP_PREFIX;

/// Fixed chunk size used for content-addressed delta sync: 1 MiB.
pub const CHUNK_SIZE: usize = 1024 * 1024;

/// Hex length of a BLAKE3 256-bit digest.
pub const BLAKE3_HEX_LEN: usize = 64;

/// Metadata for a single fixed-size chunk within a file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChunkMeta {
    pub index: u32,
    pub hash: String,
    pub size: u32,
    pub offset: u64,
}

/// Complete BLAKE3 chunk manifest for a file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileChunkManifest {
    pub content_hash: String,
    pub total_size: u64,
    pub chunks: Vec<ChunkMeta>,
}

/// Validates that `hash` is a 64-character lowercase hexadecimal BLAKE3 digest.
pub fn validate_blake3_hash(hash: &str) -> Result<(), CommonError> {
    if hash.len() != BLAKE3_HEX_LEN
        || !hash
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(CommonError::InvalidHash {
            hash: hash.to_owned(),
        });
    }
    Ok(())
}

/// Computes the lowercase hex BLAKE3 hash of an in-memory byte slice.
pub fn hash_bytes(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Returns the relative content-addressed blob storage path:
/// `blobs/<first2>/<next2>/<full_hash>`.
pub fn blob_relative_path(hash: &str) -> Result<PathBuf, CommonError> {
    validate_blake3_hash(hash)?;
    let mut path = PathBuf::from("blobs");
    path.push(&hash[0..2]);
    path.push(&hash[2..4]);
    path.push(hash);
    Ok(path)
}

/// Splits a reader into fixed 1 MiB BLAKE3-hashed chunks while computing the
/// full-file BLAKE3 hash in a single streaming pass.
pub fn chunk_reader<R: Read>(reader: &mut R) -> Result<FileChunkManifest, CommonError> {
    let mut buffer = vec![0u8; CHUNK_SIZE];
    let mut full_hasher = blake3::Hasher::new();
    let mut chunks = Vec::new();
    let mut offset: u64 = 0;
    let mut index: u32 = 0;

    loop {
        let filled = read_full_or_eof(reader, &mut buffer)?;
        if filled == 0 {
            break;
        }

        let slice = &buffer[..filled];
        full_hasher.update(slice);
        let chunk_hash = hash_bytes(slice);
        let size_u32 = u32::try_from(filled).map_err(|_| {
            CommonError::Io(std::io::Error::new(
                ErrorKind::InvalidData,
                "chunk size exceeds u32",
            ))
        })?;

        chunks.push(ChunkMeta {
            index,
            hash: chunk_hash,
            size: size_u32,
            offset,
        });

        offset += filled as u64;
        index = index.checked_add(1).ok_or_else(|| {
            CommonError::Io(std::io::Error::new(
                ErrorKind::InvalidData,
                "chunk index overflow",
            ))
        })?;
    }

    Ok(FileChunkManifest {
        content_hash: full_hasher.finalize().to_hex().to_string(),
        total_size: offset,
        chunks,
    })
}

fn read_full_or_eof<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<usize, CommonError> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => return Err(CommonError::Io(err)),
        }
    }
    Ok(filled)
}

/// Computes the `FileChunkManifest` for a file on disk.
pub fn chunk_file(path: &Path) -> Result<FileChunkManifest, CommonError> {
    let mut file = File::open(path)?;
    chunk_reader(&mut file)
}

/// Reads an exact chunk byte range `[offset .. offset + size)` from `path`.
pub fn read_chunk_at(path: &Path, offset: u64, size: u32) -> Result<Vec<u8>, CommonError> {
    let size_usize = size as usize;
    if size_usize > CHUNK_SIZE {
        return Err(CommonError::SizeMismatch {
            expected: CHUNK_SIZE as u64,
            actual: u64::from(size),
        });
    }

    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; size_usize];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// Reassembles chunks into `writer`, verifying each chunk hash, total byte count,
/// and the final full-file BLAKE3 hash.
pub fn reassemble_to_writer<W, F>(
    expected_content_hash: &str,
    expected_size: u64,
    chunk_hashes: &[String],
    mut load_chunk: F,
    writer: &mut W,
) -> Result<(), CommonError>
where
    W: Write,
    F: FnMut(&str) -> Result<Vec<u8>, CommonError>,
{
    validate_blake3_hash(expected_content_hash)?;
    for chunk_hash in chunk_hashes {
        validate_blake3_hash(chunk_hash)?;
    }

    let mut full_hasher = blake3::Hasher::new();
    let mut written: u64 = 0;

    for expected_chunk_hash in chunk_hashes {
        let bytes = load_chunk(expected_chunk_hash)?;
        let actual_chunk_hash = hash_bytes(&bytes);
        if actual_chunk_hash != *expected_chunk_hash {
            return Err(CommonError::HashMismatch {
                expected: expected_chunk_hash.clone(),
                actual: actual_chunk_hash,
            });
        }

        writer.write_all(&bytes)?;
        full_hasher.update(&bytes);
        written = written.checked_add(bytes.len() as u64).ok_or_else(|| {
            CommonError::Io(std::io::Error::new(
                ErrorKind::InvalidData,
                "total size overflow",
            ))
        })?;
    }

    if written != expected_size {
        return Err(CommonError::SizeMismatch {
            expected: expected_size,
            actual: written,
        });
    }

    let actual_content_hash = full_hasher.finalize().to_hex().to_string();
    if actual_content_hash != expected_content_hash {
        return Err(CommonError::HashMismatch {
            expected: expected_content_hash.to_owned(),
            actual: actual_content_hash,
        });
    }

    Ok(())
}

/// Atomically reassembles a file by writing to `<dest_dir>/.eggman.tmp.<uuid>`,
/// verifying chunk & full-file BLAKE3 hashes, calling `sync_all()`, and renaming
/// into `dest_path`. On any failure, removes the temporary file and leaves
/// `dest_path` untouched.
pub fn atomic_reassemble_file<F>(
    dest_path: &Path,
    expected_content_hash: &str,
    expected_size: u64,
    chunk_hashes: &[String],
    load_chunk: F,
) -> Result<(), CommonError>
where
    F: FnMut(&str) -> Result<Vec<u8>, CommonError>,
{
    let parent = match dest_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent)?;

    let tmp_name = format!("{EGGMAN_TMP_PREFIX}{}", Uuid::new_v4());
    let tmp_path = parent.join(tmp_name);

    let write_result = (|| -> Result<(), CommonError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;

        reassemble_to_writer(
            expected_content_hash,
            expected_size,
            chunk_hashes,
            load_chunk,
            &mut file,
        )?;

        file.flush()?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, dest_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CommonError::Io(err));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tempfile::tempdir;

    #[test]
    fn blob_path_layout_and_hash_validation() {
        let valid = hash_bytes(b"eggman");
        assert!(validate_blake3_hash(&valid).is_ok());
        let expected = PathBuf::from("blobs")
            .join(&valid[0..2])
            .join(&valid[2..4])
            .join(&valid);
        assert_eq!(blob_relative_path(&valid).unwrap(), expected);

        assert!(validate_blake3_hash("short").is_err());
        assert!(validate_blake3_hash(&valid.to_uppercase()).is_err());
        let mut non_hex = valid.clone();
        non_hex.replace_range(0..1, "g");
        assert!(blob_relative_path(&non_hex).is_err());
    }

    #[test]
    fn chunk_and_reassemble_empty_subchunk_exact_and_multichunk() {
        let dir = tempdir().unwrap();

        let sizes = [0usize, 12_345, CHUNK_SIZE, CHUNK_SIZE * 2 + 524_288];
        for (idx, size) in sizes.into_iter().enumerate() {
            let data: Vec<u8> = (0..size).map(|i| ((i * 31 + idx) % 251) as u8).collect();
            let src_path = dir.path().join(format!("src_{idx}.bin"));
            std::fs::write(&src_path, &data).unwrap();

            let manifest = chunk_file(&src_path).unwrap();
            assert_eq!(manifest.total_size, size as u64);
            assert_eq!(manifest.content_hash, hash_bytes(&data));

            let expected_chunks = if size == 0 {
                0
            } else {
                size.div_ceil(CHUNK_SIZE)
            };
            assert_eq!(manifest.chunks.len(), expected_chunks);

            let mut store = HashMap::new();
            for chunk in &manifest.chunks {
                let bytes = read_chunk_at(&src_path, chunk.offset, chunk.size).unwrap();
                assert_eq!(hash_bytes(&bytes), chunk.hash);
                store.insert(chunk.hash.clone(), bytes);
            }

            let chunk_hashes: Vec<String> =
                manifest.chunks.iter().map(|c| c.hash.clone()).collect();
            let dst_path = dir.path().join(format!("nested/{idx}/dst.bin"));

            atomic_reassemble_file(
                &dst_path,
                &manifest.content_hash,
                manifest.total_size,
                &chunk_hashes,
                |h| {
                    store.get(h).cloned().ok_or_else(|| {
                        CommonError::Io(std::io::Error::new(ErrorKind::NotFound, "missing chunk"))
                    })
                },
            )
            .unwrap();

            let restored = std::fs::read(&dst_path).unwrap();
            assert_eq!(restored, data);
        }
    }

    #[test]
    fn atomic_reassemble_preserves_existing_file_on_corruption_and_cleans_tmp() {
        let dir = tempdir().unwrap();
        let dest = dir.path().join("live.txt");
        std::fs::write(&dest, b"original-safe-bytes").unwrap();

        let payload = b"new-content";
        let chunk_hash = hash_bytes(payload);
        let content_hash = hash_bytes(payload);

        let err = atomic_reassemble_file(
            &dest,
            &content_hash,
            payload.len() as u64,
            std::slice::from_ref(&chunk_hash),
            |_| Ok(b"corrupted!!".to_vec()),
        )
        .unwrap_err();

        assert!(matches!(err, CommonError::HashMismatch { .. }));
        assert_eq!(std::fs::read(&dest).unwrap(), b"original-safe-bytes");

        let leftover_tmps: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(EGGMAN_TMP_PREFIX))
            .collect();
        assert!(leftover_tmps.is_empty());
    }

    #[test]
    fn reassemble_rejects_size_mismatch() {
        let payload = b"hello";
        let chunk_hash = hash_bytes(payload);
        let content_hash = hash_bytes(payload);
        let mut out = Vec::new();

        let err = reassemble_to_writer(
            &content_hash,
            999,
            &[chunk_hash],
            |_| Ok(payload.to_vec()),
            &mut out,
        )
        .unwrap_err();

        assert!(matches!(
            err,
            CommonError::SizeMismatch {
                expected: 999,
                actual: 5
            }
        ));
    }
}
