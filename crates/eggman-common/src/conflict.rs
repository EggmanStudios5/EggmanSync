use crate::error::CommonError;
use crate::path::sanitize_relative_path;

const CONFLICT_MARKER: &str = ".conflict-";
const MAX_DEVICE_NAME_LEN: usize = 48;

/// Metadata extracted from a conflict copy filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedConflict {
    pub original_path: String,
    pub device_name: String,
    pub unix_timestamp: i64,
}

/// Sanitizes a device name for safe inclusion in a conflict filename.
///
/// Keeps ASCII alphanumerics, `_`, and `-`, collapsing runs of any other
/// characters into a single `-`, trimming leading/trailing `-`, and capping
/// length at 48 bytes. Falls back to `"device"` if nothing remains.
pub fn sanitize_device_name(device_name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;

    for ch in device_name.chars() {
        if out.len() >= MAX_DEVICE_NAME_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
            prev_dash = false;
        } else if ch == '-' {
            if !out.is_empty() && !prev_dash {
                out.push('-');
                prev_dash = true;
            }
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }

    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "device".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn split_stem_and_ext(filename: &str) -> (&str, Option<&str>) {
    if let Some(rest) = filename.strip_prefix('.') {
        if let Some(dot_idx) = rest.rfind('.') {
            if dot_idx > 0 && dot_idx < rest.len() - 1 {
                let split_at = 1 + dot_idx;
                return (&filename[..split_at], Some(&filename[split_at + 1..]));
            }
        }
        return (filename, None);
    }

    if let Some(dot_idx) = filename.rfind('.') {
        if dot_idx > 0 && dot_idx < filename.len() - 1 {
            return (&filename[..dot_idx], Some(&filename[dot_idx + 1..]));
        }
    }

    (filename, None)
}

/// Generates a conflict filename alongside `original_rel_path`:
/// `<parent>/<stem>.conflict-<device_name>-<unix_timestamp>.<ext>`
/// (or without `.<ext>` when the original file has no extension).
pub fn conflict_file_path(
    original_rel_path: &str,
    device_name: &str,
    unix_timestamp: i64,
) -> Result<String, CommonError> {
    let sanitized = sanitize_relative_path(original_rel_path)?;
    let (parent, filename) = match sanitized.rsplit_once('/') {
        Some((p, f)) => (Some(p), f),
        None => (None, sanitized.as_str()),
    };

    let safe_device = sanitize_device_name(device_name);
    let (stem, ext) = split_stem_and_ext(filename);

    let conflict_name = match ext {
        Some(ext) => format!("{stem}{CONFLICT_MARKER}{safe_device}-{unix_timestamp}.{ext}"),
        None => format!("{stem}{CONFLICT_MARKER}{safe_device}-{unix_timestamp}"),
    };

    let combined = match parent {
        Some(p) => format!("{p}/{conflict_name}"),
        None => conflict_name,
    };

    sanitize_relative_path(&combined)
}

/// Parses a conflict relative path back into the original path, device name,
/// and unix timestamp if it matches the Eggman Sync conflict naming convention.
pub fn parse_conflict_filename(rel_path: &str) -> Option<ParsedConflict> {
    let sanitized = sanitize_relative_path(rel_path).ok()?;
    let (parent, filename) = match sanitized.rsplit_once('/') {
        Some((p, f)) => (Some(p), f),
        None => (None, sanitized.as_str()),
    };

    let marker_idx = filename.rfind(CONFLICT_MARKER)?;
    let stem = &filename[..marker_idx];
    if stem.is_empty() {
        return None;
    }

    let after_marker = &filename[marker_idx + CONFLICT_MARKER.len()..];
    let (meta_part, ext_opt) = match after_marker.split_once('.') {
        Some((meta, ext)) => {
            if ext.is_empty() || ext.contains('.') {
                return None;
            }
            (meta, Some(ext))
        }
        None => (after_marker, None),
    };

    let (before_dash, after_dash) = meta_part.rsplit_once('-')?;
    if after_dash.is_empty() || !after_dash.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let (device_name, ts_str) = if let Some(stripped_device) = before_dash.strip_suffix('-') {
        let neg_start = stripped_device.len() + 1;
        (stripped_device, &meta_part[neg_start..])
    } else {
        (before_dash, after_dash)
    };

    if device_name.is_empty() {
        return None;
    }

    let unix_timestamp = ts_str.parse::<i64>().ok()?;
    let orig_filename = match ext_opt {
        Some(ext) => format!("{stem}.{ext}"),
        None => stem.to_owned(),
    };

    let orig_combined = match parent {
        Some(p) => format!("{p}/{orig_filename}"),
        None => orig_filename,
    };

    let original_path = sanitize_relative_path(&orig_combined).ok()?;
    Some(ParsedConflict {
        original_path,
        device_name: device_name.to_owned(),
        unix_timestamp,
    })
}

/// Returns `true` if `rel_path` matches the Eggman Sync conflict naming format.
pub fn is_conflict_filename(rel_path: &str) -> bool {
    parse_conflict_filename(rel_path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_device_name_handles_dirty_and_empty_inputs() {
        assert_eq!(sanitize_device_name("MacBook Pro (16\")"), "MacBook-Pro-16");
        assert_eq!(sanitize_device_name("workstation_01"), "workstation_01");
        assert_eq!(sanitize_device_name("///---***"), "device");
        assert_eq!(sanitize_device_name(""), "device");

        let long = "a".repeat(100);
        assert_eq!(sanitize_device_name(&long).len(), MAX_DEVICE_NAME_LEN);
    }

    #[test]
    fn conflict_path_generation_and_parsing_round_trip() {
        let cases = [
            ("scene.ac", "laptop", 1_735_000_000i64, "scene.conflict-laptop-1735000000.ac"),
            (
                "projects/art/hero.png",
                "Arch Desk!",
                1_700_000_001,
                "projects/art/hero.conflict-Arch-Desk-1700000001.png",
            ),
            (
                "archive.tar.gz",
                "node_1",
                0,
                "archive.tar.conflict-node_1-0.gz",
            ),
            ("Makefile", "dev-box", 42, "Makefile.conflict-dev-box-42"),
            (
                ".gitignore",
                "dev-box",
                123,
                ".gitignore.conflict-dev-box-123",
            ),
            (
                "config/.env.local",
                "dev-box",
                -5,
                "config/.env.conflict-dev-box--5.local",
            ),
        ];

        for (orig, dev, ts, expected) in cases {
            let generated = conflict_file_path(orig, dev, ts).unwrap();
            assert_eq!(generated, expected);
            assert!(is_conflict_filename(&generated));

            let parsed = parse_conflict_filename(&generated).unwrap();
            assert_eq!(parsed.original_path, orig);
            assert_eq!(parsed.device_name, sanitize_device_name(dev));
            assert_eq!(parsed.unix_timestamp, ts);
        }
    }

    #[test]
    fn non_conflict_filenames_are_not_flagged() {
        let normals = [
            "report.pdf",
            "notes.conflict.txt",
            "draft.conflict-device-notanumber.txt",
            "draft.conflict--123.txt",
            ".conflict-device-123.txt",
            "file.conflict-device-123.a.b",
        ];

        for path in normals {
            assert!(
                !is_conflict_filename(path),
                "expected '{path}' not to be treated as conflict file"
            );
        }
    }
}
