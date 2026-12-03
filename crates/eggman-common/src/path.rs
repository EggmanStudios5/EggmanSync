use std::fmt;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::config::FOLDER_CONFIG_FILENAME;
use crate::error::CommonError;

/// Prefix used for atomic temporary files during download/config writes.
pub const EGGMAN_TMP_PREFIX: &str = ".eggman.tmp.";

/// Maximum allowed length (in bytes) of a normalized relative path.
pub const MAX_RELATIVE_PATH_LEN: usize = 4096;

/// Maximum allowed length (in bytes) of a single path segment.
pub const MAX_SEGMENT_LEN: usize = 255;

/// Temporary, OS metadata, and VCS patterns ignored by default during folder sync.
pub const DEFAULT_IGNORE_PATTERNS: &[&str] = &[
    "*.tmp",
    "*.part",
    "*.swp",
    "~*",
    ".eggman.tmp*",
    ".DS_Store",
    "Thumbs.db",
    ".git/**",
];

const FORBIDDEN_SEGMENT_CHARS: &[char] = &['<', '>', ':', '"', '|', '?', '*'];

/// Sanitizes and normalizes a relative path into canonical forward-slash form.
///
/// Rejects empty paths, leading/trailing separators, empty segments (`a//b`),
/// `.` / `..` segments, Windows drive letters, UNC paths, NUL/control bytes,
/// and cross-platform reserved filename characters.
pub fn sanitize_relative_path(raw: &str) -> Result<String, CommonError> {
    if raw.is_empty() {
        return Err(CommonError::InvalidPath {
            path: raw.to_owned(),
            reason: "path cannot be empty".to_owned(),
        });
    }

    if raw.len() > MAX_RELATIVE_PATH_LEN {
        return Err(CommonError::InvalidPath {
            path: raw.to_owned(),
            reason: format!("path exceeds maximum length of {MAX_RELATIVE_PATH_LEN} bytes"),
        });
    }

    if raw.bytes().any(|b| b == 0 || b < 0x20 || b == 0x7F) {
        return Err(CommonError::InvalidPath {
            path: raw.to_owned(),
            reason: "path contains NUL or control characters".to_owned(),
        });
    }

    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(CommonError::InvalidPath {
            path: raw.to_owned(),
            reason: "absolute or UNC paths are not allowed".to_owned(),
        });
    }

    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(CommonError::InvalidPath {
            path: raw.to_owned(),
            reason: "drive-prefixed paths are not allowed".to_owned(),
        });
    }

    if raw.ends_with('/') || raw.ends_with('\\') {
        return Err(CommonError::InvalidPath {
            path: raw.to_owned(),
            reason: "trailing path separator is not allowed".to_owned(),
        });
    }

    let normalized = raw.replace('\\', "/");
    let mut segments = Vec::new();

    for segment in normalized.split('/') {
        if segment.is_empty() {
            return Err(CommonError::InvalidPath {
                path: raw.to_owned(),
                reason: "empty path segment is not allowed".to_owned(),
            });
        }

        if segment == "." || segment == ".." {
            return Err(CommonError::InvalidPath {
                path: raw.to_owned(),
                reason: format!("traversal segment '{segment}' is not allowed"),
            });
        }

        if segment.len() > MAX_SEGMENT_LEN {
            return Err(CommonError::InvalidPath {
                path: raw.to_owned(),
                reason: format!("segment '{segment}' exceeds {MAX_SEGMENT_LEN} bytes"),
            });
        }

        if segment.chars().any(|c| FORBIDDEN_SEGMENT_CHARS.contains(&c)) {
            return Err(CommonError::InvalidPath {
                path: raw.to_owned(),
                reason: format!("segment '{segment}' contains forbidden characters"),
            });
        }

        segments.push(segment);
    }

    Ok(segments.join("/"))
}

/// Validated, canonical forward-slash relative path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SafeRelativePath(String);

impl SafeRelativePath {
    /// Parses and validates a relative path.
    pub fn new(raw: impl AsRef<str>) -> Result<Self, CommonError> {
        let sanitized = sanitize_relative_path(raw.as_ref())?;
        Ok(Self(sanitized))
    }

    /// Returns the normalized `/`-separated string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Returns the parent directory path if this path is nested.
    pub fn parent(&self) -> Option<&str> {
        self.0.rsplit_once('/').map(|(parent, _)| parent)
    }

    /// Returns the final filename segment.
    pub fn file_name(&self) -> &str {
        self.0
            .rsplit_once('/')
            .map(|(_, name)| name)
            .unwrap_or(&self.0)
    }

    /// Converts into a platform `PathBuf` of normal relative components.
    pub fn to_path_buf(&self) -> PathBuf {
        let mut buf = PathBuf::new();
        for segment in self.0.split('/') {
            buf.push(segment);
        }
        buf
    }
}

impl AsRef<str> for SafeRelativePath {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for SafeRelativePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for SafeRelativePath {
    type Error = CommonError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<&str> for SafeRelativePath {
    type Error = CommonError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl Serialize for SafeRelativePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for SafeRelativePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

/// Resolves `relative` strictly within `root`, rejecting traversal and symlink escapes.
///
/// Works even if the target file (and non-existing parent subdirectories) have not
/// been created yet, while checking every existing prefix along the path for symlinks
/// and canonical containment inside `root`.
pub fn resolve_within_root(root: &Path, relative: &str) -> Result<PathBuf, CommonError> {
    let safe = SafeRelativePath::new(relative)?;
    let canonical_root = std::fs::canonicalize(root)?;

    let mut current = canonical_root.clone();
    let mut deepest_existing = canonical_root.clone();

    for component in safe.to_path_buf().components() {
        let Component::Normal(part) = component else {
            return Err(CommonError::InvalidPath {
                path: relative.to_owned(),
                reason: "unexpected non-normal path component".to_owned(),
            });
        };

        current.push(part);

        match std::fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(CommonError::PathEscape {
                        path: safe.0,
                    });
                }
                deepest_existing = std::fs::canonicalize(&current)?;
                if !deepest_existing.starts_with(&canonical_root) {
                    return Err(CommonError::PathEscape {
                        path: safe.0,
                    });
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                // Remaining segments do not exist on disk yet; keep checking lexical
                // construction and verify deepest existing ancestor stays inside root.
            }
            Err(err) => return Err(CommonError::Io(err)),
        }
    }

    if !deepest_existing.starts_with(&canonical_root) {
        return Err(CommonError::PathEscape { path: safe.0 });
    }

    Ok(canonical_root.join(safe.to_path_buf()))
}

/// Matches a single path segment or string against a glob pattern supporting `*` and `?`.
pub fn matches_glob(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = text.chars().collect();

    let mut p_idx = 0;
    let mut t_idx = 0;
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0;

    while t_idx < txt.len() {
        if p_idx < pat.len() && (pat[p_idx] == '?' || pat[p_idx] == txt[t_idx]) {
            p_idx += 1;
            t_idx += 1;
        } else if p_idx < pat.len() && pat[p_idx] == '*' {
            star_idx = Some(p_idx);
            match_idx = t_idx;
            p_idx += 1;
        } else if let Some(s_idx) = star_idx {
            p_idx = s_idx + 1;
            match_idx += 1;
            t_idx = match_idx;
        } else {
            return false;
        }
    }

    while p_idx < pat.len() && pat[p_idx] == '*' {
        p_idx += 1;
    }

    p_idx == pat.len()
}

fn matches_segment_sequence(pat_segs: &[&str], path_segs: &[&str]) -> bool {
    let mut p_idx = 0;
    let mut t_idx = 0;
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0;

    while t_idx < path_segs.len() {
        if p_idx < pat_segs.len() && pat_segs[p_idx] == "**" {
            star_idx = Some(p_idx);
            match_idx = t_idx;
            p_idx += 1;
        } else if p_idx < pat_segs.len() && matches_glob(pat_segs[p_idx], path_segs[t_idx]) {
            p_idx += 1;
            t_idx += 1;
        } else if let Some(s_idx) = star_idx {
            p_idx = s_idx + 1;
            match_idx += 1;
            t_idx = match_idx;
        } else {
            return false;
        }
    }

    while p_idx < pat_segs.len() && pat_segs[p_idx] == "**" {
        p_idx += 1;
    }

    p_idx == pat_segs.len()
}

/// Evaluates whether a relative path matches a single ignore pattern.
///
/// Patterns without `/` match against every path segment (e.g. `*.tmp` matches
/// `nested/draft.tmp`). Patterns with `/` match against the full relative path
/// using `**` for zero or more directory levels (e.g. `.git/**` matches `.git`
/// and `.git/HEAD`).
pub fn matches_ignore_pattern(rel_path: &str, pattern: &str) -> bool {
    let norm_path = rel_path.replace('\\', "/");
    let norm_path = norm_path.trim_matches('/');
    if norm_path.is_empty() {
        return false;
    }

    let norm_pat = pattern.replace('\\', "/");
    let norm_pat = norm_pat.trim().trim_start_matches("./").trim_matches('/');
    if norm_pat.is_empty() {
        return false;
    }

    let path_segs: Vec<&str> = norm_path.split('/').filter(|s| !s.is_empty()).collect();
    if path_segs.is_empty() {
        return false;
    }

    if norm_pat.contains('/') {
        let pat_segs: Vec<&str> = norm_pat.split('/').filter(|s| !s.is_empty()).collect();
        matches_segment_sequence(&pat_segs, &path_segs)
    } else {
        path_segs.iter().any(|seg| matches_glob(norm_pat, seg))
    }
}

/// Returns `true` if `rel_path` should be excluded from syncing by default rules,
/// `.eggmansync` metadata rules, or `custom_patterns`.
pub fn should_ignore_path(rel_path: &str, custom_patterns: &[String]) -> bool {
    if matches_ignore_pattern(rel_path, FOLDER_CONFIG_FILENAME) {
        return true;
    }

    if DEFAULT_IGNORE_PATTERNS
        .iter()
        .any(|pat| matches_ignore_pattern(rel_path, pat))
    {
        return true;
    }

    custom_patterns
        .iter()
        .any(|pat| matches_ignore_pattern(rel_path, pat))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn sanitize_accepts_valid_and_normalizes_backslashes() {
        assert_eq!(sanitize_relative_path("readme.md").unwrap(), "readme.md");
        assert_eq!(
            sanitize_relative_path(r"art\scenes\hero_v2.ac").unwrap(),
            "art/scenes/hero_v2.ac"
        );
        assert_eq!(
            sanitize_relative_path(".hidden/.env.local").unwrap(),
            ".hidden/.env.local"
        );
    }

    #[test]
    fn sanitize_rejects_traversal_and_unsafe_paths() {
        let bad_inputs = [
            "",
            "/",
            "\\",
            "/etc/passwd",
            r"\\server\share\file.txt",
            "C:file.txt",
            r"C:\Windows\System32",
            "..",
            ".",
            "a/../b",
            "a/./b",
            "a//b",
            "a/b/",
            r"a\b\",
            "bad\0name",
            "bad\nname",
            "bad*name",
            "bad?name",
            "bad<name>",
        ];

        for raw in bad_inputs {
            assert!(
                sanitize_relative_path(raw).is_err(),
                "expected '{raw}' to be rejected"
            );
        }

        let too_long_seg = "a".repeat(MAX_SEGMENT_LEN + 1);
        assert!(sanitize_relative_path(&too_long_seg).is_err());

        let too_long_path = vec!["aaaa"; 1025].join("/");
        assert!(sanitize_relative_path(&too_long_path).is_err());
    }

    #[test]
    fn safe_relative_path_serde_validates_on_deserialize() {
        let valid: SafeRelativePath = serde_json::from_str(r#""folder\\sub\\file.txt""#).unwrap();
        assert_eq!(valid.as_str(), "folder/sub/file.txt");
        assert_eq!(valid.parent(), Some("folder/sub"));
        assert_eq!(valid.file_name(), "file.txt");

        let invalid: Result<SafeRelativePath, _> = serde_json::from_str(r#""../secret.txt""#);
        assert!(invalid.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_within_root_blocks_symlinks_and_allows_nested_new_paths() {
        use std::os::unix::fs::symlink;

        let base = tempdir().unwrap();
        let root = base.path().join("workspace");
        let outside = base.path().join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.txt"), b"top-secret").unwrap();

        let nested_new = resolve_within_root(&root, "assets/textures/wood.png").unwrap();
        assert_eq!(
            nested_new,
            std::fs::canonicalize(&root)
                .unwrap()
                .join("assets/textures/wood.png")
        );

        symlink(outside.join("secret.txt"), root.join("link_file.txt")).unwrap();
        assert!(matches!(
            resolve_within_root(&root, "link_file.txt"),
            Err(CommonError::PathEscape { .. })
        ));

        symlink(&outside, root.join("link_dir")).unwrap();
        assert!(matches!(
            resolve_within_root(&root, "link_dir/secret.txt"),
            Err(CommonError::PathEscape { .. })
        ));
    }

    #[test]
    fn ignore_patterns_cover_all_defaults_and_custom_rules() {
        let custom = vec!["build/**".to_owned(), "*.bak".to_owned()];

        let ignored = [
            ".eggmansync",
            "sub/.eggmansync",
            "draft.tmp",
            "nested/render.tmp",
            "download.part",
            "nested/.notes.swp",
            "~lock.doc",
            "docs/~$report.docx",
            ".eggman.tmp.1234",
            "nested/.eggman.tmp.abcd",
            ".DS_Store",
            "photos/.DS_Store",
            "Thumbs.db",
            "photos/Thumbs.db",
            ".git",
            ".git/HEAD",
            ".git/objects/ab/1234",
            "build",
            "build/output.bin",
            "assets/scene.bak",
        ];

        for path in ignored {
            assert!(
                should_ignore_path(path, &custom),
                "expected '{path}' to be ignored"
            );
        }

        let kept = [
            "scene.ac",
            "assets/textures/albedo.png",
            ".github/workflows/release.yml",
            "builder/notes.txt",
            "my.tmp.keep",
            "backup/report.pdf",
        ];

        for path in kept {
            assert!(
                !should_ignore_path(path, &custom),
                "expected '{path}' NOT to be ignored"
            );
        }
    }
}
