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
mod tests {
    use super::*;

    #[test]
    fn accepts_ordinary_relative_paths() {
        assert_eq!(
            normalize_relative("references/REFERENCE.md").unwrap(),
            "references/REFERENCE.md"
        );
        assert_eq!(
            normalize_relative("./scripts/run.py").unwrap(),
            "scripts/run.py"
        );
        assert_eq!(
            normalize_relative("assets\\logo.png").unwrap(),
            "assets/logo.png"
        );
        assert_eq!(normalize_relative(".hidden").unwrap(), ".hidden");
        assert_eq!(normalize_relative("console.md").unwrap(), "console.md");
        assert_eq!(normalize_relative("com10.txt").unwrap(), "com10.txt");
    }

    #[test]
    fn rejects_every_traversal_variant() {
        use PathRejection::*;
        let cases: &[(&str, PathRejection)] = &[
            ("", Empty),
            (".", Empty),
            ("./", EmptyComponent),
            ("..", ParentTraversal),
            ("../secret", ParentTraversal),
            ("a/../../b", ParentTraversal),
            ("a/..", ParentTraversal),
            ("a\\..\\..\\b", ParentTraversal),
            ("..\\windows\\win.ini", ParentTraversal),
            ("/etc/passwd", Absolute),
            ("\\windows\\system32", Absolute),
            ("\\\\server\\share\\x", Absolute),
            ("\\\\?\\C:\\x", Absolute),
            ("\\\\.\\PhysicalDrive0", Absolute),
            ("//server/share", Absolute),
            ("C:\\Windows\\win.ini", DriveOrStream),
            ("C:/Windows/win.ini", DriveOrStream),
            ("C:relative.txt", DriveOrStream),
            ("notes.md:hidden", DriveOrStream),
            ("notes.md::$DATA", DriveOrStream),
            ("dir:$I30:$INDEX_ALLOCATION/x", DriveOrStream),
            ("a//b", EmptyComponent),
            ("a/b/", EmptyComponent),
            ("a/.. /b", TrailingDotOrSpace),
            ("a/.../b", TrailingDotOrSpace),
            ("SKILL.md.", TrailingDotOrSpace),
            ("SKILL.md ", TrailingDotOrSpace),
            ("a\0b", ControlCharacter),
            ("a\nb", ControlCharacter),
            ("a/b?.md", ForbiddenCharacter('?')),
            ("a/*.md", ForbiddenCharacter('*')),
            ("a<b", ForbiddenCharacter('<')),
            ("a\u{FF0F}..\u{FF0F}b", ForbiddenCharacter('\u{FF0F}')),
        ];
        for (input, want) in cases {
            assert_eq!(
                normalize_relative(input).as_ref(),
                Err(want),
                "input {input:?}"
            );
        }
        assert_eq!(
            normalize_relative("a/".repeat(40).trim_end_matches('/')),
            Err(TooDeep)
        );
        assert_eq!(normalize_relative(&"x".repeat(2000)), Err(TooLong));
    }

    #[test]
    fn rejects_windows_device_names() {
        for name in [
            "NUL",
            "nul",
            "CON",
            "con.txt",
            "PRN",
            "AUX",
            "COM1",
            "com9.md",
            "LPT1",
            "LPT0",
            "COM\u{b9}",
            "CONIN$",
            "CONOUT$",
            "refs/NUL",
            "refs/nul.tar.gz",
            "aux.h",
        ] {
            assert!(
                matches!(normalize_relative(name), Err(PathRejection::DeviceName(_))),
                "{name} must be rejected"
            );
        }
        // "NUL " and "NUL." are caught by the trailing dot/space rule first.
        assert_eq!(
            normalize_relative("NUL "),
            Err(PathRejection::TrailingDotOrSpace)
        );
    }

    /// `mklink /J` creates a directory junction without needing any privilege.
    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "mklink failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[cfg(windows)]
    #[test]
    fn junctions_cannot_be_used_to_escape_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("secret.txt"), "secret").unwrap();
        let root = tmp.path().join("root");
        fs::create_dir_all(root.join("refs")).unwrap();
        fs::write(root.join("refs/ok.md"), "ok").unwrap();
        junction(&root.join("refs").join("link"), &outside);
        junction(&root.join("self"), &root.join("refs"));
        // The file is reachable through the junction as far as the OS is concerned...
        assert_eq!(
            fs::read_to_string(root.join("refs/link/secret.txt")).unwrap(),
            "secret"
        );
        // ...but not through read_within, whether the junction leaves the root or stays inside it.
        for path in ["refs/link/secret.txt", "refs/link", "self/ok.md"] {
            let err = read_within(&root, path, 100).unwrap_err();
            assert!(
                matches!(
                    err,
                    SkillError::InvalidPath {
                        reason: PathRejection::Symlink | PathRejection::ReparsePoint,
                        ..
                    }
                ),
                "{path}: {err:?}"
            );
        }
        assert_eq!(read_within(&root, "refs/ok.md", 100).unwrap(), b"ok");
        // A root that is itself reached through a junction still confines reads to its target.
        junction(&tmp.path().join("alias"), &root);
        assert_eq!(
            read_within(&tmp.path().join("alias"), "refs/ok.md", 100).unwrap(),
            b"ok"
        );
        assert!(read_within(&tmp.path().join("alias"), "refs/link/secret.txt", 100).is_err());
    }

    #[test]
    fn symlinks_cannot_be_used_to_escape_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let outside = tmp.path().join("outside.txt");
        fs::write(&outside, "secret").unwrap();
        let root = tmp.path().join("root");
        fs::create_dir(&root).unwrap();
        let link = root.join("link.txt");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&outside, &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, &link);
        if made.is_err() {
            // Creating symbolic links on Windows needs Developer Mode or elevation; junctions are covered above.
            eprintln!("skipping: this account cannot create symbolic links");
            return;
        }
        let err = read_within(&root, "link.txt", 100).unwrap_err();
        assert!(
            matches!(
                err,
                SkillError::InvalidPath {
                    reason: PathRejection::Symlink,
                    ..
                }
            ),
            "{err:?}"
        );
    }

    #[test]
    fn read_within_enforces_size_and_kind() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("refs")).unwrap();
        fs::write(dir.path().join("refs/a.md"), b"hello").unwrap();
        assert_eq!(read_within(dir.path(), "refs/a.md", 10).unwrap(), b"hello");
        assert!(matches!(
            read_within(dir.path(), "refs/a.md", 4),
            Err(SkillError::TooLarge { .. })
        ));
        assert!(matches!(
            read_within(dir.path(), "refs", 10),
            Err(SkillError::InvalidPath {
                reason: PathRejection::NotAFile,
                ..
            })
        ));
        assert!(matches!(
            read_within(dir.path(), "refs/missing.md", 10),
            Err(SkillError::NotFound { .. })
        ));
    }
}
