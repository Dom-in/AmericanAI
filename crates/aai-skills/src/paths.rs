//! Path safety.
//!
//! Every path that originates outside this crate — a file an agent asks to
//! read, an archive entry name, a path in a manifest — goes through
//! [`normalize_relative`] before it is joined to anything, and every read of
//! installed content goes through [`read_within`]. The first is purely lexical
//! and platform independent (the Windows rules are applied on every OS so a
//! package behaves the same everywhere); the second re-checks on the real
//! filesystem, because a lexically clean path can still pass through a
//! symlink or an NTFS junction.

use crate::error::{SkillError, SkillResult};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Longest accepted relative path, in bytes.
pub const MAX_PATH_BYTES: usize = 1024;
/// Deepest accepted nesting.
pub const MAX_PATH_DEPTH: usize = 32;

/// Why a path was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathRejection {
    Empty,
    TooLong,
    TooDeep,
    /// Starts with `/` or `\` (rooted, UNC or device path).
    Absolute,
    /// Contains `:` — a drive letter (`C:\x`, `C:x`) or an NTFS alternate data stream (`f.txt:s`).
    DriveOrStream,
    /// Contains a `..` component.
    ParentTraversal,
    /// Contains an empty component (`a//b`, trailing slash).
    EmptyComponent,
    ControlCharacter,
    /// A character Windows forbids or treats as a wildcard, or a look-alike path separator.
    ForbiddenCharacter(char),
    /// A component ends in `.` or a space; Windows silently strips these, so `x.` aliases `x`.
    TrailingDotOrSpace,
    /// A Windows device name such as `NUL`, `CON` or `COM1`, with or without an extension.
    DeviceName(String),
    /// A component on disk is a symbolic link.
    Symlink,
    /// A component on disk is a junction or another reparse point.
    ReparsePoint,
    /// The path resolved outside the root it was supposed to stay in.
    OutsideRoot,
    NotAFile,
}

impl fmt::Display for PathRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the path is empty"),
            Self::TooLong => write!(f, "the path is longer than {MAX_PATH_BYTES} bytes"),
            Self::TooDeep => write!(f, "the path is nested deeper than {MAX_PATH_DEPTH} levels"),
            Self::Absolute => f.write_str("absolute paths are not allowed"),
            Self::DriveOrStream => {
                f.write_str("':' is not allowed (drive letters and alternate data streams)")
            }
            Self::ParentTraversal => f.write_str("'..' is not allowed"),
            Self::EmptyComponent => f.write_str("empty path components are not allowed"),
            Self::ControlCharacter => f.write_str("control characters are not allowed"),
            Self::ForbiddenCharacter(c) => write!(f, "character {c:?} is not allowed"),
            Self::TrailingDotOrSpace => {
                f.write_str("a path component may not end with '.' or a space")
            }
            Self::DeviceName(n) => write!(f, "{n:?} is a reserved Windows device name"),
            Self::Symlink => f.write_str("the path passes through a symbolic link"),
            Self::ReparsePoint => {
                f.write_str("the path passes through a junction or reparse point")
            }
            Self::OutsideRoot => f.write_str("the path resolves outside its root"),
            Self::NotAFile => f.write_str("the path is not a regular file"),
        }
    }
}

/// Validate an untrusted relative path and return it in canonical form:
/// forward slashes, no `.` components.
///
/// Both `/` and `\` are treated as separators on every platform. Leading `./`
/// is tolerated because skill instructions commonly write `./references/x.md`.
pub fn normalize_relative(input: &str) -> Result<String, PathRejection> {
    if input.is_empty() {
        return Err(PathRejection::Empty);
    }
    if input.len() > MAX_PATH_BYTES {
        return Err(PathRejection::TooLong);
    }
    if input.chars().any(|c| c.is_control()) {
        return Err(PathRejection::ControlCharacter);
    }
    if input.starts_with(['/', '\\']) {
        return Err(PathRejection::Absolute);
    }
    if input.contains(':') {
        return Err(PathRejection::DriveOrStream);
    }
    let mut parts: Vec<&str> = Vec::new();
    for comp in input.split(['/', '\\']) {
        match comp {
            "" => return Err(PathRejection::EmptyComponent),
            "." => continue,
            ".." => return Err(PathRejection::ParentTraversal),
            _ => {}
        }
        if comp.ends_with(['.', ' ']) {
            return Err(PathRejection::TrailingDotOrSpace);
        }
        if let Some(c) = comp.chars().find(|c| is_forbidden_char(*c)) {
            return Err(PathRejection::ForbiddenCharacter(c));
        }
        if is_windows_device_name(comp) {
            return Err(PathRejection::DeviceName(comp.to_string()));
        }
        parts.push(comp);
    }
    if parts.is_empty() {
        return Err(PathRejection::Empty);
    }
    if parts.len() > MAX_PATH_DEPTH {
        return Err(PathRejection::TooDeep);
    }
    Ok(parts.join("/"))
}

/// Characters refused in any component: Windows-invalid and wildcard
/// characters, plus Unicode characters that render like a path separator.
fn is_forbidden_char(c: char) -> bool {
    matches!(
        c,
        '<' | '>'
            | '"'
            | '|'
            | '?'
            | '*'
            | '\u{2215}'
            | '\u{2044}'
            | '\u{29F5}'
            | '\u{29F8}'
            | '\u{FF0F}'
            | '\u{FF3C}'
            | '\u{FF1A}'
    )
}

/// Whether a file name is one of the legacy DOS device names that Windows
/// resolves to a device regardless of directory or extension (`NUL.txt` is
/// still the null device).
pub fn is_windows_device_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = stem.strip_prefix(prefix) {
            let mut chars = rest.chars();
            if let (Some(d), None) = (chars.next(), chars.next()) {
                // Windows also accepts the superscript digits ¹ ² ³ here.
                if d.is_ascii_digit() || matches!(d, '\u{b9}' | '\u{b2}' | '\u{b3}') {
                    return true;
                }
            }
        }
    }
    false
}

/// True for symbolic links and, on Windows, for junctions and every other
/// reparse point (mount points, cloud placeholders, app execution aliases).
pub(crate) fn link_kind(md: &fs::Metadata) -> Option<PathRejection> {
    if md.file_type().is_symlink() {
        return Some(PathRejection::Symlink);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if md.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Some(PathRejection::ReparsePoint);
        }
    }
    None
}

/// Resolve `relative` under `root` without ever following a link.
///
/// Each component is inspected with `symlink_metadata`; then, as a second
/// independent check, both ends are canonicalised and the result must still
/// be inside the root. Returns the path to open.
pub(crate) fn resolve_within(root: &Path, relative: &str) -> SkillResult<PathBuf> {
    let normal = normalize_relative(relative).map_err(|r| SkillError::path(relative, r))?;
    let mut current = root.to_path_buf();
    for comp in normal.split('/') {
        current.push(comp);
        let md = match fs::symlink_metadata(&current) {
            Ok(md) => md,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(SkillError::not_found("file", normal));
            }
            Err(e) => return Err(SkillError::io(format!("inspecting {normal}"), e)),
        };
        if let Some(reason) = link_kind(&md) {
            return Err(SkillError::path(relative, reason));
        }
    }
    let canon_root =
        fs::canonicalize(root).map_err(|e| SkillError::io("resolving the skill root", e))?;
    let canon =
        fs::canonicalize(&current).map_err(|e| SkillError::io(format!("resolving {normal}"), e))?;
    if !canon.starts_with(&canon_root) {
        return Err(SkillError::path(relative, PathRejection::OutsideRoot));
    }
    Ok(current)
}

/// Read a regular file under `root`, refusing links, escapes and anything
/// larger than `max_bytes`. The cap is enforced on the bytes actually read,
/// not on the size the filesystem reported.
pub fn read_within(root: &Path, relative: &str, max_bytes: u64) -> SkillResult<Vec<u8>> {
    let path = resolve_within(root, relative)?;
    let md = fs::symlink_metadata(&path)
        .map_err(|e| SkillError::io(format!("inspecting {relative}"), e))?;
    if !md.is_file() {
        return Err(SkillError::path(relative, PathRejection::NotAFile));
    }
    if md.len() > max_bytes {
        return Err(SkillError::TooLarge {
            what: format!("file {relative}"),
            limit: max_bytes,
        });
    }
    let file =
        fs::File::open(&path).map_err(|e| SkillError::io(format!("opening {relative}"), e))?;
    let mut buf = Vec::with_capacity(md.len() as usize);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| SkillError::io(format!("reading {relative}"), e))?;
    if buf.len() as u64 > max_bytes {
        return Err(SkillError::TooLarge {
            what: format!("file {relative}"),
            limit: max_bytes,
        });
    }
    Ok(buf)
}

#[cfg(test)]
#[path = "paths_tests.rs"]
mod tests;
