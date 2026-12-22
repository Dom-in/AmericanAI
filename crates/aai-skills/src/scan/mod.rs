//! Static scan of a fetched package, run before the user reviews it.
//!
//! The scan reads; it never executes anything. It produces [`Finding`]s for
//! the reviewer. Structural checks (scripts and executables present, files the
//! manifest does not mention, odd file names, undeclared permissions) are
//! exact. The text checks are **heuristics**: phrase matching for instructions
//! that look like prompt injection or self-escalation. They catch careless and
//! copy-pasted attacks, they produce false positives on legitimate security
//! documentation, and anyone who rewords, translates or encodes their text
//! gets past them. A clean scan is therefore not evidence that a package is
//! safe, and nothing in this crate says it is.

mod agents;
mod checks;
mod code;
mod report;
mod rules;
#[cfg(test)]
mod tests;
mod text;

pub use checks::tool_covered;
pub use report::{Finding, FindingKind, HEURISTIC_NOTICE, ScanReport, Severity};
pub use text::scan_text_findings;

use crate::inventory::FileEntry;
use crate::manifest::{FIRST_PARTY_PREFIX, MANIFEST_FILE, PackageManifest};
use crate::market::claims_first_party;
use crate::paths::read_within;
use crate::signature::{SIGNATURE_FILE, SignatureRecord, SignatureState};
use crate::skill::ParsedSkill;
use checks::{check_filename, check_permissions, declared_paths};
use code::{Code, classify_code, read_head};
use std::path::Path;
use text::scan_text;

/// Text files larger than this are not phrase-scanned (reported as a finding instead).
const MAX_TEXT_SCAN_BYTES: u64 = 1024 * 1024;
/// Cap on findings from one rule in one file, so a hostile file cannot flood the report.
const MAX_PER_RULE_PER_FILE: usize = 5;
/// Cap on the whole report.
const MAX_FINDINGS: usize = 400;
const EXCERPT_CHARS: usize = 160;

/// Everything the scan needs to know about one skill.
pub struct ScannedSkill<'a> {
    /// Directory of the skill inside the package.
    pub rel_dir: &'a str,
    pub parsed: &'a ParsedSkill,
}

/// Inputs to [`scan_package`].
pub struct ScanInput<'a> {
    /// Root of the fetched package on disk.
    pub root: &'a Path,
    pub manifest: &'a PackageManifest,
    /// True when there was no manifest file and metadata was inferred from a bare skill.
    pub inferred: bool,
    pub files: &'a [FileEntry],
    pub skills: &'a [ScannedSkill<'a>],
    pub signature: &'a SignatureRecord,
    /// Findings already produced while extracting or copying.
    pub ingest: Vec<Finding>,
}

struct Report {
    findings: Vec<Finding>,
    truncated: bool,
}

impl Report {
    fn push(&mut self, f: Finding) {
        if self.findings.len() >= MAX_FINDINGS {
            self.truncated = true;
        } else {
            self.findings.push(f);
        }
    }
}

/// Only content built into AmericanAI may present itself as AmericanAI. A
/// third-party package whose publisher, name or skill author uses the name is
/// flagged: the marketplace never shows it as official, and the reviewer has
/// to acknowledge the finding to install it.
fn check_impersonation(r: &mut Report, input: &ScanInput<'_>) {
    if input.manifest.id.starts_with(FIRST_PARTY_PREFIX) {
        // Only the built-in installer can stage these ids (see staging).
        return;
    }
    let m = input.manifest;
    // A skill proposal the owner approved is written by the app itself under
    // this publisher; the name and skill authors are still checked.
    let learned = m.id.starts_with(crate::proposal::LEARNED_PACKAGE_PREFIX)
        && (m.publisher == crate::proposal::LEARNED_PUBLISHER
            || m.publisher == crate::proposal::LEGACY_LEARNED_PUBLISHER);
    let mut claims: Vec<String> = [("publisher", &m.publisher), ("name", &m.name)]
        .into_iter()
        .filter(|(field, _)| !(learned && *field == "publisher"))
        .filter(|(_, v)| claims_first_party(v))
        .map(|(field, v)| format!("{field} {v:?}"))
        .collect();
    for s in input.skills {
        if let Some(author) = s.parsed.meta.metadata.get("author")
            && claims_first_party(author)
        {
            claims.push(format!("skill {} author {author:?}", s.rel_dir));
        }
    }
    if !claims.is_empty() {
        r.push(Finding::new(
            Severity::High,
            FindingKind::Provenance,
            (!input.inferred).then_some(MANIFEST_FILE),
            format!(
                "this third-party package presents itself as AmericanAI ({}); only skills built into the app are from AmericanAI",
                claims.join(", ")
            ),
        ));
    }
}

/// Run every check and assemble the report. Findings are ordered most severe first.
pub fn scan_package(mut input: ScanInput<'_>) -> ScanReport {
    let mut r = Report {
        findings: Vec::new(),
        truncated: false,
    };
    for f in std::mem::take(&mut input.ingest) {
        r.push(f);
    }

    if let SignatureState::Invalid { reason } = &input.signature.state {
        r.push(Finding::new(
            Severity::Critical,
            FindingKind::InvalidSignature,
            Some(SIGNATURE_FILE),
            format!("the package carries a signature that does not verify: {reason}"),
        ));
    }

    check_permissions(&mut r, &input);
    check_impersonation(&mut r, &input);
    let declared = declared_paths(&input);
    let mut scripts_present = false;
    let mut files_scanned = 0usize;

    for file in input.files {
        check_filename(&mut r, &file.path);
        if !input.inferred && !declared.covers(&file.path) {
            r.push(Finding::new(
                Severity::Medium,
                FindingKind::UndeclaredFile,
                Some(&file.path),
                "this file is in the package but not part of anything the manifest declares",
            ));
        }
        let head = read_head(input.root, &file.path);
        match classify_code(&file.path, head.as_deref()) {
            Code::Native(what) => r.push(Finding::new(
                Severity::High,
                FindingKind::ExecutablePresent,
                Some(&file.path),
                format!("{what}. AmericanAI never runs package files itself; check why a skill package ships one"),
            )),
            Code::Script(what) => {
                scripts_present = true;
                r.push(Finding::new(
                    Severity::Medium,
                    FindingKind::ScriptPresent,
                    Some(&file.path),
                    format!("{what}. It is stored but never run by the skills layer; running it needs the `scripts` permission and happens under the tool layer's controls"),
                ));
            }
            Code::None => {}
        }
        if file.size > MAX_TEXT_SCAN_BYTES {
            r.push(Finding::new(
                Severity::Low,
                FindingKind::NotScanned,
                Some(&file.path),
                format!("the file is {} bytes; text heuristics only examine files up to {MAX_TEXT_SCAN_BYTES} bytes", file.size),
            ));
            continue;
        }
        match read_within(input.root, &file.path, MAX_TEXT_SCAN_BYTES) {
            Ok(bytes) => {
                files_scanned += 1;
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    scan_text(&mut r, &file.path, text);
                }
            }
            Err(e) => r.push(Finding::new(
                Severity::Medium,
                FindingKind::NotScanned,
                Some(&file.path),
                format!("the file could not be read for scanning: {e}"),
            )),
        }
    }

    if scripts_present && !input.manifest.permissions.scripts && !input.inferred {
        r.push(Finding::new(
            Severity::High,
            FindingKind::PermissionMismatch,
            Some(MANIFEST_FILE),
            "the package contains scripts but its manifest does not request the `scripts` permission; they cannot be granted and will not be runnable",
        ));
    }

    for (kind, path) in input.manifest.contents.files() {
        use crate::manifest::ContentKind::*;
        let must_be_json = matches!(kind, RoleTemplate | CompanyTemplate | WorkflowTemplate)
            || path.to_lowercase().ends_with(".json");
        if !must_be_json {
            continue;
        }
        match read_within(input.root, path, MAX_TEXT_SCAN_BYTES) {
            Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Err(e) => r.push(Finding::new(
                    Severity::Medium,
                    FindingKind::InvalidContent,
                    Some(path),
                    format!("declared as a JSON template but does not parse: {e}"),
                )),
                Ok(value) if kind == RoleTemplate => {
                    agents::check_agent_file(&mut r, path, &value, &input.manifest.permissions);
                }
                Ok(_) => {}
            },
            Err(e) => r.push(Finding::new(
                Severity::Medium,
                FindingKind::InvalidContent,
                Some(path),
                format!("declared template could not be read: {e}"),
            )),
        }
    }

    for skill in input.skills {
        let file = format!("{}/{}", skill.rel_dir, crate::skill::SKILL_FILE);
        for w in &skill.parsed.warnings {
            let mut f = Finding::new(
                Severity::Info,
                FindingKind::SpecDeviation,
                Some(&file),
                w.to_string(),
            );
            f.line = w.line;
            r.push(f);
        }
        if !skill.parsed.meta.name.is_ascii() {
            r.push(Finding::new(
                Severity::Low,
                FindingKind::SuspiciousFilename,
                Some(&file),
                format!("the skill name {:?} contains non-ASCII characters; check it is not imitating another skill's name", skill.parsed.meta.name),
            ));
        }
    }

    r.findings.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
    ScanReport {
        findings: r.findings,
        files_scanned,
        truncated: r.truncated,
        notice: HEURISTIC_NOTICE.to_string(),
    }
}
