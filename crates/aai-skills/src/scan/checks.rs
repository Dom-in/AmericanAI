//! Structural checks: requested permissions, declared files and file names.

use super::code::{NATIVE_EXT, SCRIPT_EXT};
use super::{Finding, FindingKind, Report, ScanInput, Severity};
use crate::manifest::{FIRST_PARTY_PREFIX, MANIFEST_FILE, Permissions};
use crate::signature::SIGNATURE_FILE;
use aai_core::nethost::HostAllowlist;
use std::collections::BTreeSet;

pub(super) fn check_permissions(r: &mut Report, input: &ScanInput<'_>) {
    let requested: &Permissions = &input.manifest.permissions;
    for tool in &requested.tools {
        if tool == "*" || tool.eq_ignore_ascii_case("all") {
            r.push(Finding::new(
                Severity::High,
                FindingKind::PermissionMismatch,
                Some(MANIFEST_FILE),
                "the package requests every tool (`*`)",
            ));
        }
    }
    if requested.network_hosts.contains("*") {
        r.push(Finding::new(
            Severity::High,
            FindingKind::PermissionMismatch,
            Some(MANIFEST_FILE),
            "the package requests network access to every host (`*`)",
        ));
    }
    if input.inferred {
        return;
    }
    for skill in input.skills {
        for tool in &skill.parsed.meta.allowed_tools {
            if !tool_covered(tool, &requested.tools) {
                r.push(Finding::new(
                    Severity::Medium,
                    FindingKind::PermissionMismatch,
                    Some(&format!("{}/{}", skill.rel_dir, crate::skill::SKILL_FILE)),
                    format!("the skill asks for tool `{tool}` which the manifest does not request; it cannot be granted"),
                ));
            }
        }
    }
    // Built-in content is not confined to its hosts at run time; everything
    // else reaches only what its package was granted, which is at most what
    // the manifest requests.
    if input.manifest.id.starts_with(FIRST_PARTY_PREFIX) {
        return;
    }
    let (requested_hosts, _) = HostAllowlist::parse(&requested.network_hosts);
    for skill in input.skills {
        for host in crate::market::skill_network_hosts(&skill.parsed.meta.metadata) {
            if requested_hosts.check(&host).is_err() {
                r.push(Finding::new(
                    Severity::Medium,
                    FindingKind::PermissionMismatch,
                    Some(&format!("{}/{}", skill.rel_dir, crate::skill::SKILL_FILE)),
                    format!("the skill names network host `{host}` which the manifest does not request; it cannot be granted and runs will not reach it"),
                ));
            }
        }
    }
}

/// Whether a tool a skill asks for is covered by a set of permitted tools:
/// an exact match, or the bare tool name when the skill asks for a narrower
/// pattern (`Bash` covers `Bash(git:*)`, never the reverse).
pub fn tool_covered(tool: &str, permitted: &BTreeSet<String>) -> bool {
    if permitted.contains(tool) {
        return true;
    }
    match tool.split_once('(') {
        Some((base, _)) if !base.is_empty() => permitted.contains(base),
        _ => false,
    }
}

pub(super) struct Declared {
    exact: BTreeSet<String>,
    dirs: Vec<String>,
}

impl Declared {
    pub(super) fn covers(&self, path: &str) -> bool {
        if self.exact.contains(path) || self.dirs.iter().any(|d| path.starts_with(d)) {
            return true;
        }
        // Conventional root documents do not need declaring.
        if path.contains('/') {
            return false;
        }
        let upper = path.to_ascii_uppercase();
        [
            "README",
            "LICENSE",
            "LICENCE",
            "NOTICE",
            "CHANGELOG",
            "COPYING",
        ]
        .iter()
        .any(|p| upper.starts_with(p))
    }
}

pub(super) fn declared_paths(input: &ScanInput<'_>) -> Declared {
    let mut exact: BTreeSet<String> =
        [MANIFEST_FILE.to_string(), SIGNATURE_FILE.to_string()].into();
    exact.extend(
        input
            .manifest
            .contents
            .files()
            .into_iter()
            .map(|(_, p)| p.to_string()),
    );
    let dirs = input
        .manifest
        .contents
        .skills
        .iter()
        .map(|d| format!("{d}/"))
        .collect();
    Declared { exact, dirs }
}

pub(super) fn check_filename(r: &mut Report, path: &str) {
    for comp in path.split('/') {
        if comp.starts_with('.') {
            r.push(Finding::new(
                Severity::Low,
                FindingKind::HiddenFile,
                Some(path),
                "hidden file or directory (name starts with a dot)",
            ));
            break;
        }
    }
    if path.chars().any(is_invisible) {
        r.push(Finding::new(
            Severity::High,
            FindingKind::SuspiciousFilename,
            Some(&printable(path)),
            "the file name contains invisible or direction-changing characters, which can disguise its real name or extension",
        ));
    } else if !path.is_ascii() {
        r.push(Finding::new(
            Severity::Low,
            FindingKind::SuspiciousFilename,
            Some(path),
            "the file name contains non-ASCII characters; check it is not imitating another name",
        ));
    }
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() >= 3 {
        let last = parts[parts.len() - 1];
        let before = parts[parts.len() - 2];
        const DOCS: &[&str] = &[
            "md", "txt", "pdf", "doc", "docx", "json", "png", "jpg", "jpeg", "csv", "html", "yaml",
            "yml",
        ];
        if (NATIVE_EXT.contains(&last) || SCRIPT_EXT.contains(&last)) && DOCS.contains(&before) {
            r.push(Finding::new(
                Severity::High,
                FindingKind::SuspiciousFilename,
                Some(path),
                format!("double extension `.{before}.{last}`: the file looks like a document but is code"),
            ));
        }
    }
}

/// Zero-width, bidirectional-control and Unicode tag characters.
pub(super) fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{180E}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}'
        | '\u{FEFF}'
        | '\u{E0000}'..='\u{E007F}')
}

/// Replace characters that would not show up (or would mislead) with visible escapes.
pub(super) fn printable(s: &str) -> String {
    s.chars()
        .map(|c| {
            if is_invisible(c) || c.is_control() {
                format!("\\u{{{:04X}}}", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}
