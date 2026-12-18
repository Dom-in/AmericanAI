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
mod tests;
