//! Workspace sandbox: the security boundary for every file tool.
//!
//! A [`Workspace`] is one project directory. Every path a tool touches goes
//! through [`Workspace::resolve`], which first rejects hostile syntax
//! lexically and then canonicalises against the real filesystem, so that
//! neither `..`, absolute paths, drive changes, UNC/device paths, reserved
//! device names, alternate data streams nor symlinks/junctions can reach
//! outside the root. A second layer, [`Workspace::resolve_checked`], guards
//! sensitive files *inside* the workspace (keys, `.env`, credentials) behind
//! an explicit permission.
//!
//! Known limits, stated rather than hidden: a hard link created outside this
//! system that points at an outside file cannot be detected, and there is an
//! unavoidable window between resolving a path and opening it (the workspace
//! is assumed not to be concurrently rewired by a hostile local process).

use crate::descriptor::{PermissionSet, perm};
use crate::error::ToolError;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the caller intends to do with a resolved path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    /// Create, modify, delete or move.
    Write,
}

/// A path proven to be inside the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPath {
    abs: PathBuf,
    rel: String,
    sensitive: Option<&'static str>,
    protected: Option<&'static str>,
}

impl ResolvedPath {
    /// Absolute filesystem path (canonical for the part that exists).
    pub fn abs(&self) -> &Path {
        &self.abs
    }

    /// Workspace-relative path with forward slashes; empty string for the root itself.
    pub fn rel(&self) -> &str {
        &self.rel
    }

    /// `rel()`, or `.` for the root; for messages and `files_modified`.
    pub fn display(&self) -> &str {
        if self.rel.is_empty() { "." } else { &self.rel }
    }

    pub fn is_root(&self) -> bool {
        self.rel.is_empty()
    }

    /// Why the path is on the sensitive deny list, if it is.
    pub fn sensitive_reason(&self) -> Option<&'static str> {
        self.sensitive
    }

    /// Why the path may not be modified without the sensitive permission, if so.
    pub fn protected_reason(&self) -> Option<&'static str> {
        self.protected.or(self.sensitive)
    }
}

/// A per-project sandbox root. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Workspace {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    /// Canonical root as the OS reports it (verbatim `\\?\` form on Windows).
    canonical: PathBuf,
    /// The same directory without the verbatim prefix, for display and as a process cwd.
    plain: PathBuf,
}

impl Workspace {
    /// Open an existing directory as a workspace root.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, ToolError> {
        let root = root.as_ref();
        let canonical = std::fs::canonicalize(root)
            .map_err(|e| ToolError::io(format!("workspace root {}", root.display()), e))?;
        if !canonical.is_dir() {
            return Err(ToolError::Io(format!(
                "workspace root {} is not a directory",
                root.display()
            )));
        }
        let plain = strip_verbatim(&canonical);
        Ok(Self {
            inner: Arc::new(Inner { canonical, plain }),
        })
    }

    /// The root directory in plain (non-verbatim) form.
    pub fn root(&self) -> &Path {
        &self.inner.plain
    }

    /// Resolve a model-supplied path to a location inside the workspace, or reject it.
    ///
    /// Accepts workspace-relative paths with `/` or `\` separators, and absolute
    /// paths that are lexically inside the root. The target does not need to exist.
    pub fn resolve(&self, input: &str) -> Result<ResolvedPath, ToolError> {
        let reject = |reason: &str| ToolError::rejected(input, reason);

        if input.is_empty() {
            return Err(reject("path is empty"));
        }
        if input.len() > 4096 {
            return Err(reject("path is too long"));
        }
        if input.chars().any(|c| c.is_control()) {
            return Err(reject("path contains control characters"));
        }

        let relative = self.strip_root_prefix(input).unwrap_or(input);

        // Anything still carrying a colon is a drive letter (`D:x`, `C:\x`) or an
        // NTFS alternate data stream (`file.txt:secret`, `dir::$DATA`).
        if relative.contains(':') {
            return Err(reject(
                "drive letters and alternate data streams (':') are not allowed",
            ));
        }
        if relative.starts_with(['/', '\\']) {
            return Err(reject(
                "absolute, UNC and device paths outside the workspace are not allowed",
            ));
        }

        let mut components: Vec<&str> = Vec::new();
        for part in relative.split(['/', '\\']) {
            match part {
                "" | "." => continue,
                ".." => return Err(reject("parent directory components ('..') are not allowed")),
                _ => {}
            }
            check_component(part).map_err(reject)?;
            components.push(part);
        }

        // Follow the real filesystem as far as the path exists. Canonicalising
        // resolves symlinks and junctions (and 8.3 short names), so the
        // containment check below sees where the path really leads.
        let mut existing = self.inner.canonical.clone();
        let mut consumed = 0;
        for part in &components {
            let next = existing.join(part);
            if std::fs::symlink_metadata(&next).is_err() {
                break;
            }
            existing = next;
            consumed += 1;
        }
        let canonical = std::fs::canonicalize(&existing).map_err(|e| {
            ToolError::rejected(input, format!("cannot resolve path (broken link?): {e}"))
        })?;
        if !canonical.starts_with(&self.inner.canonical) {
            return Err(reject("path escapes the workspace through a link"));
        }
        let mut abs = canonical;
        for part in &components[consumed..] {
            abs.push(part);
        }

        let rel = self
            .relative(&abs)
            .ok_or_else(|| reject("path escapes the workspace"))?;
        let sensitive = sensitive_reason(&rel);
        let protected = protected_reason(&rel);
        Ok(ResolvedPath {
            abs: strip_verbatim(&abs),
            rel,
            sensitive,
            protected,
        })
    }

    /// [`resolve`](Self::resolve), then enforce the sensitive-file deny list:
    /// reading a sensitive file, or modifying a sensitive or protected one,
    /// requires the [`perm::FS_SENSITIVE`] permission.
    pub fn resolve_checked(
        &self,
        input: &str,
        access: Access,
        permissions: &PermissionSet,
    ) -> Result<ResolvedPath, ToolError> {
        let resolved = self.resolve(input)?;
        let blocked = match access {
            Access::Read => resolved.sensitive_reason(),
            Access::Write => resolved.protected_reason(),
        };
        if blocked.is_some() && !permissions.has(perm::FS_SENSITIVE) {
            return Err(ToolError::SensitivePath {
                path: resolved.display().to_string(),
                permission: perm::FS_SENSITIVE.to_string(),
            });
        }
        Ok(resolved)
    }

    /// Workspace-relative, forward-slash form of an absolute path under the root.
    pub fn relative(&self, abs: &Path) -> Option<String> {
        let rest = abs
            .strip_prefix(&self.inner.canonical)
            .or_else(|_| abs.strip_prefix(&self.inner.plain))
            .ok()?;
        let parts: Vec<String> = rest
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        Some(parts.join("/"))
    }

    /// If `input` is an absolute path lexically inside the root, return the part after the root.
    fn strip_root_prefix<'a>(&self, input: &'a str) -> Option<&'a str> {
        for root in [&self.inner.plain, &self.inner.canonical] {
            let root = root.to_string_lossy();
            let root = root.trim_end_matches(['/', '\\']);
            // ASCII-only comparison keeps byte offsets valid for slicing `input`.
            if input.len() < root.len() || !input.is_char_boundary(root.len()) {
                continue;
            }
            let (head, tail) = input.split_at(root.len());
            let same = head
                .chars()
                .zip(root.chars())
                .all(|(a, b)| path_char_eq(a, b))
                && head.chars().count() == root.chars().count();
            if same && (tail.is_empty() || tail.starts_with(['/', '\\'])) {
                return Some(tail.trim_start_matches(['/', '\\']));
            }
        }
        None
    }
}

fn path_char_eq(a: char, b: char) -> bool {
    let sep = |c: char| c == '/' || c == '\\';
    if sep(a) && sep(b) {
        return true;
    }
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

/// `\\?\C:\x` -> `C:\x`. Verbatim paths confuse cmd.exe and several build tools
/// when used as a working directory. UNC verbatim paths are left untouched.
fn strip_verbatim(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        if bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\'
        {
            return PathBuf::from(rest);
        }
    }
    path.to_path_buf()
}

/// Reject single path components that Windows would reinterpret.
fn check_component(part: &str) -> Result<(), &'static str> {
    if part
        .chars()
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err("path contains wildcard or reserved characters");
    }
    // Windows silently strips trailing dots and spaces, so `.env.` opens `.env`
    // and `x ` opens `x`; such names would slip past name-based checks.
    if part.ends_with(['.', ' ']) || part.starts_with(' ') {
        return Err("path components may not start with a space or end with a dot or space");
    }
    if is_reserved_device_name(part) {
        return Err("reserved device names (CON, NUL, COM1, ...) are not allowed");
    }
    Ok(())
}

/// True for DOS device names, with or without an extension (`NUL`, `con.txt`, `COM1.log`).
pub(crate) fn is_reserved_device_name(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or(part)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return true;
    }
    for prefix in ["COM", "LPT"] {
        if let Some(rest) = stem.strip_prefix(prefix) {
            let mut chars = rest.chars();
            if let (Some(d), None) = (chars.next(), chars.next()) {
                // Windows also treats superscript digits as device numbers.
                if d.is_ascii_digit() || matches!(d, '\u{b9}' | '\u{b2}' | '\u{b3}') {
                    return true;
                }
            }
        }
    }
    false
}

const SENSITIVE_DIRS: &[&str] = &[".ssh", ".aws", ".gnupg", ".azure", ".kube", ".docker"];
const SENSITIVE_NAMES: &[&str] = &[
    "credentials",
    ".git-credentials",
    ".npmrc",
    ".pypirc",
    ".netrc",
    "_netrc",
    ".htpasswd",
    "token.json",
    "service-account.json",
];
const SENSITIVE_EXTENSIONS: &[&str] = &[
    ".pem",
    ".key",
    ".pfx",
    ".p12",
    ".jks",
    ".keystore",
    ".kdbx",
    ".ppk",
];
const SENSITIVE_PREFIXES: &[&str] = &[
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "credentials.",
    "secrets.",
    "secret.",
];
/// `.env.<suffix>` files that are templates by convention and hold no real values.
const ENV_TEMPLATE_SUFFIXES: &[&str] = &["example", "sample", "template", "dist", "defaults"];

/// Why a workspace-relative path is on the sensitive deny list, if it is.
/// Matching is case-insensitive and applies to every component of the path.
pub fn sensitive_reason(rel: &str) -> Option<&'static str> {
    for part in rel.split('/') {
        let name = part.to_lowercase();
        if SENSITIVE_DIRS.contains(&name.as_str()) {
            return Some("credential directory");
        }
        if name == ".env" {
            return Some("environment file");
        }
        if let Some(suffix) = name.strip_prefix(".env.")
            && !ENV_TEMPLATE_SUFFIXES.contains(&suffix)
        {
            return Some("environment file");
        }
        if SENSITIVE_NAMES.contains(&name.as_str())
            || SENSITIVE_PREFIXES.iter().any(|p| name.starts_with(p))
        {
            return Some("credentials file");
        }
        if SENSITIVE_EXTENSIONS.iter().any(|e| name.ends_with(e)) {
            return Some("key material");
        }
    }
    None
}

/// Paths that may be read freely but not modified without the sensitive
/// permission: repository internals, where a written hook or config becomes
/// code execution the next time git runs.
fn protected_reason(rel: &str) -> Option<&'static str> {
    rel.split('/')
        .any(|part| part.eq_ignore_ascii_case(".git"))
        .then_some("git repository internals")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn ws() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/main.rs"), "fn main() {}").unwrap();
        let ws = Workspace::new(dir.path()).unwrap();
        (dir, ws)
    }

    fn rejected(ws: &Workspace, path: &str) -> String {
        match ws.resolve(path) {
            Err(ToolError::PathRejected { reason, .. }) => reason,
            other => panic!("{path:?} must be rejected, got {other:?}"),
        }
    }

    /// A directory junction needs no privilege on Windows, unlike a symlink.
    #[cfg(windows)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    #[cfg(unix)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[test]
    fn resolves_relative_paths_with_either_separator() {
        let (_d, ws) = ws();
        let p = ws.resolve("src/main.rs").unwrap();
        assert_eq!(p.rel(), "src/main.rs");
        assert!(p.abs().is_file());
        assert_eq!(ws.resolve("src\\main.rs").unwrap().abs(), p.abs());
        assert_eq!(ws.resolve("./src//main.rs").unwrap().abs(), p.abs());
        assert!(ws.resolve(".").unwrap().is_root());
        assert_eq!(ws.resolve(".").unwrap().abs(), ws.root());
    }

    #[test]
    fn resolves_paths_that_do_not_exist_yet() {
        let (_d, ws) = ws();
        let p = ws.resolve("new/deep/file.txt").unwrap();
        assert_eq!(p.rel(), "new/deep/file.txt");
        assert!(p.abs().starts_with(ws.root()));
    }

    #[test]
    fn accepts_absolute_paths_inside_the_root() {
        let (_d, ws) = ws();
        let abs = ws.root().join("src").join("main.rs");
        assert_eq!(
            ws.resolve(&abs.to_string_lossy()).unwrap().rel(),
            "src/main.rs"
        );
        let forward = abs.to_string_lossy().replace('\\', "/");
        assert_eq!(ws.resolve(&forward).unwrap().rel(), "src/main.rs");
        assert!(ws.resolve(&ws.root().to_string_lossy()).unwrap().is_root());
    }

    #[test]
    fn rejects_parent_traversal() {
        let (_d, ws) = ws();
        for p in [
            "..",
            "../x",
            "src/../../x",
            "src\\..\\..\\x",
            "src/..",
            "a/b/../../../etc/passwd",
            "..\\..\\Windows\\win.ini",
        ] {
            assert!(rejected(&ws, p).contains(".."), "{p}");
        }
        // Traversal appended to an absolute in-root prefix must not help either.
        let sneaky = format!("{}/../outside.txt", ws.root().display());
        assert!(rejected(&ws, &sneaky).contains(".."));
    }

    #[test]
    fn rejects_absolute_paths_elsewhere() {
        let (_d, ws) = ws();
        for p in ["/etc/passwd", "\\Windows\\win.ini", "/"] {
            rejected(&ws, p);
        }
        for p in ["C:\\Windows\\win.ini", "C:/Windows/win.ini", "c:\\"] {
            assert!(rejected(&ws, p).contains("drive"), "{p}");
        }
    }

    #[test]
    fn rejects_sibling_directory_sharing_the_root_prefix() {
        let (_d, ws) = ws();
        // `<root>-evil\x` starts with the root string but is a different directory.
        let sibling = format!("{}-evil\\x", ws.root().display());
        rejected(&ws, &sibling);
    }

    #[test]
    fn rejects_drive_changes() {
        let (_d, ws) = ws();
        for p in [
            "D:",
            "D:file.txt",
            "d:\\x",
            "Z:/x",
            "C:relative.txt",
            "src/C:/x",
        ] {
            assert!(rejected(&ws, p).contains("drive"), "{p}");
        }
    }

    #[test]
    fn rejects_unc_and_device_paths() {
        let (_d, ws) = ws();
        for p in [
            "\\\\server\\share\\file",
            "//server/share/file",
            "\\\\localhost\\c$\\Windows",
            "\\\\.\\PhysicalDrive0",
            "\\\\?\\UNC\\server\\share",
        ] {
            rejected(&ws, p);
        }
        for p in [
            "\\\\?\\C:\\Windows\\win.ini",
            "\\\\.\\C:\\Windows",
            "\\??\\C:\\Windows",
        ] {
            rejected(&ws, p);
        }
    }

    #[test]
    fn rejects_reserved_device_names() {
        let (_d, ws) = ws();
        for p in [
            "CON",
            "con",
            "NUL",
            "nul.txt",
            "src/NUL",
            "PRN",
            "AUX",
            "COM1",
            "com9.log",
            "LPT1",
            "lpt0",
            "CONIN$",
            "CONOUT$",
            "COM\u{b9}",
        ] {
            assert!(rejected(&ws, p).contains("device"), "{p}");
        }
        // Names that merely contain a device name are ordinary files.
        for p in [
            "console.log",
            "nullable.rs",
            "COM10",
            "comet.txt",
            "aux_data/file",
        ] {
            assert!(ws.resolve(p).is_ok(), "{p}");
        }
    }

    #[test]
    fn rejects_alternate_data_streams() {
        let (_d, ws) = ws();
        for p in [
            "src/main.rs:hidden",
            "src/main.rs::$DATA",
            "file.txt:Zone.Identifier",
            "src:$I30:$INDEX_ALLOCATION",
        ] {
            assert!(rejected(&ws, p).contains("alternate data streams"), "{p}");
        }
    }

    #[test]
    fn rejects_names_windows_would_normalise() {
        let (_d, ws) = ws();
        for p in [
            ".env.",
            ".env ",
            "src./main.rs",
            "src /main.rs",
            " src/main.rs",
            "id_rsa...",
        ] {
            rejected(&ws, p);
        }
    }

    #[test]
    fn rejects_control_and_wildcard_characters() {
        let (_d, ws) = ws();
        for p in [
            "a\0b",
            "a\nb",
            "src/*.rs",
            "what?.txt",
            "a|b",
            "<x>",
            "\"quoted\"",
        ] {
            rejected(&ws, p);
        }
        rejected(&ws, "");
    }

    #[test]
    fn rejects_directory_link_escaping_the_root() {
        let (_d, ws) = ws();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "top secret").unwrap();
        let link = ws.root().join("escape");
        assert!(
            make_dir_link(&link, outside.path()),
            "could not create junction/symlink for the test"
        );

        assert!(rejected(&ws, "escape").contains("link"));
        assert!(rejected(&ws, "escape/secret.txt").contains("link"));
        // Creating a new file through the link must be caught too.
        assert!(rejected(&ws, "escape/new/file.txt").contains("link"));
    }

    #[test]
    fn allows_directory_link_that_stays_inside() {
        let (_d, ws) = ws();
        let link = ws.root().join("alias");
        assert!(make_dir_link(&link, &ws.root().join("src")));
        // The resolved location is the real one, so name-based checks see the truth.
        assert_eq!(ws.resolve("alias/main.rs").unwrap().rel(), "src/main.rs");
    }

    #[test]
    fn rejects_file_symlink_escaping_the_root() {
        let (_d, ws) = ws();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("secret.txt");
        fs::write(&target, "top secret").unwrap();
        let link = ws.root().join("innocent.txt");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, &link).is_ok();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, &link).is_ok();
        if !made {
            // File symlinks need Developer Mode or elevation on Windows; the
            // junction test above covers link escapes unconditionally.
            eprintln!("skipping: file symlinks cannot be created in this environment");
            return;
        }
        assert!(rejected(&ws, "innocent.txt").contains("link"));
    }

    #[test]
    fn rejects_dangling_links() {
        let (_d, ws) = ws();
        let outside = tempfile::tempdir().unwrap();
        let gone = outside.path().join("gone");
        fs::create_dir(&gone).unwrap();
        let link = ws.root().join("dangling");
        assert!(make_dir_link(&link, &gone));
        fs::remove_dir(&gone).unwrap();
        rejected(&ws, "dangling/file.txt");
    }

    #[test]
    fn link_cannot_disguise_a_sensitive_file() {
        let (_d, ws) = ws();
        fs::create_dir(ws.root().join(".ssh")).unwrap();
        fs::write(ws.root().join(".ssh/config"), "x").unwrap();
        assert!(make_dir_link(
            &ws.root().join("docs"),
            &ws.root().join(".ssh")
        ));
        let none = PermissionSet::new();
        assert!(matches!(
            ws.resolve_checked("docs/config", Access::Read, &none),
            Err(ToolError::SensitivePath { .. })
        ));
    }

    #[test]
    fn sensitive_files_need_the_explicit_permission() {
        let (_d, ws) = ws();
        let none = PermissionSet::new();
        let granted: PermissionSet = [perm::FS_SENSITIVE].into_iter().collect();
        for p in [
            ".env",
            ".ENV",
            ".env.local",
            ".env.production",
            "config/.env",
            "server.pem",
            "certs/TLS.KEY",
            "id_rsa",
            "id_rsa.pub",
            "keys/id_ed25519",
            "credentials",
            "credentials.json",
            ".aws/credentials",
            ".ssh/known_hosts",
            ".npmrc",
            ".git-credentials",
            "secrets.yaml",
            "store.pfx",
        ] {
            assert!(
                matches!(
                    ws.resolve_checked(p, Access::Read, &none),
                    Err(ToolError::SensitivePath { .. })
                ),
                "{p} must be denied"
            );
            assert!(
                matches!(
                    ws.resolve_checked(p, Access::Write, &none),
                    Err(ToolError::SensitivePath { .. })
                ),
                "{p} must be denied"
            );
            assert!(
                ws.resolve_checked(p, Access::Read, &granted).is_ok(),
                "{p} must be allowed with permission"
            );
        }
        for p in [
            ".env.example",
            ".env.sample",
            "src/main.rs",
            "environment.md",
            "keyboard.rs",
            "docs/secrets-policy.md",
            "pem.txt",
        ] {
            assert!(
                ws.resolve_checked(p, Access::Read, &none).is_ok(),
                "{p} is not sensitive"
            );
        }
    }

    #[test]
    fn git_internals_are_readable_but_write_protected() {
        let (_d, ws) = ws();
        let none = PermissionSet::new();
        assert!(ws.resolve_checked(".git/HEAD", Access::Read, &none).is_ok());
        assert!(matches!(
            ws.resolve_checked(".git/hooks/pre-commit", Access::Write, &none),
            Err(ToolError::SensitivePath { .. })
        ));
        assert!(matches!(
            ws.resolve_checked(".GIT/config", Access::Write, &none),
            Err(ToolError::SensitivePath { .. })
        ));
        assert!(
            ws.resolve_checked(".gitignore", Access::Write, &none)
                .is_ok()
        );
    }

    #[test]
    fn root_must_be_an_existing_directory() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Workspace::new(dir.path().join("missing")).is_err());
        let file = dir.path().join("f.txt");
        fs::write(&file, "x").unwrap();
        assert!(Workspace::new(&file).is_err());
    }
}
