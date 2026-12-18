//! Report types: severities, finding kinds, findings and the report itself.

use serde::{Deserialize, Serialize};

/// Shown with every report so no UI can present the scan as a guarantee.
pub const HEURISTIC_NOTICE: &str = "This scan is a heuristic aid for the reviewer. It matches known phrasing and file patterns; \
it cannot prove a package is safe and will miss reworded, translated or encoded instructions. Read the contents before approving.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    /// A script (by extension, location or `#!` line). Never run by this crate.
    ScriptPresent,
    /// A native executable, installer or shortcut.
    ExecutablePresent,
    /// An archive entry whose path was absolute, escaped the root or was otherwise unsafe; not extracted.
    ArchiveUnsafePath,
    /// A symbolic link or reparse point in an archive or folder; not followed, not copied.
    LinkSkipped,
    /// A file present in the package but not declared by its manifest.
    UndeclaredFile,
    HiddenFile,
    /// Invisible, direction-changing or look-alike characters, or a misleading double extension, in a file name.
    SuspiciousFilename,
    /// Text that tells the agent to disregard its instructions or adopt a new role.
    PromptInjection,
    /// Text that tries to switch off approvals or widen its own permissions.
    PermissionEscalation,
    /// Text that directs the agent at credentials or secrets.
    SecretAccess,
    /// Text that directs the agent to send data out.
    Exfiltration,
    /// Text that tells the agent to hide something from the user.
    Concealment,
    /// Text that has the agent download and run code, or run obfuscated code.
    RemoteCode,
    /// Invisible characters or HTML comments in instruction text.
    HiddenText,
    /// The contents want more than the manifest requests, or the request is unbounded.
    PermissionMismatch,
    /// A signature file is present and wrong.
    InvalidSignature,
    /// A template that should be JSON does not parse.
    InvalidContent,
    /// A deviation from the Agent Skills specification that was tolerated.
    SpecDeviation,
    /// Something the scan could not examine.
    NotScanned,
    /// Publisher, version or provenance changed in a way the reviewer should notice.
    Provenance,
}

/// One thing the reviewer should look at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: Severity,
    pub kind: FindingKind,
    /// Path inside the package, when the finding is about a file.
    pub file: Option<String>,
    /// 1-based line, for text findings.
    pub line: Option<usize>,
    pub message: String,
    /// The matching text, truncated and stripped of control characters. Untrusted.
    pub excerpt: Option<String>,
}

impl Finding {
    pub fn new(
        severity: Severity,
        kind: FindingKind,
        file: Option<&str>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            kind,
            file: file.map(str::to_string),
            line: None,
            message: message.into(),
            excerpt: None,
        }
    }
}

/// Result of the static scan, stored with the package version and shown at review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanReport {
    pub findings: Vec<Finding>,
    pub files_scanned: usize,
    /// True when the report hit its size cap and later findings were dropped.
    pub truncated: bool,
    /// Always [`HEURISTIC_NOTICE`].
    pub notice: String,
}

impl ScanReport {
    pub fn empty() -> Self {
        Self {
            findings: Vec::new(),
            files_scanned: 0,
            truncated: false,
            notice: HEURISTIC_NOTICE.to_string(),
        }
    }

    pub fn max_severity(&self) -> Option<Severity> {
        self.findings.iter().map(|f| f.severity).max()
    }

    /// Findings at `High` or above: approval requires the reviewer to acknowledge these explicitly.
    pub fn serious(&self) -> impl Iterator<Item = &Finding> {
        self.findings
            .iter()
            .filter(|f| f.severity >= Severity::High)
    }

    pub fn has(&self, kind: FindingKind) -> bool {
        self.findings.iter().any(|f| f.kind == kind)
    }
}
