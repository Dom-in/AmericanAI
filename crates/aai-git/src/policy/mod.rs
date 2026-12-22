//! Repository policy: what AI employees may change, push and merge.
//!
//! The policy is plain typed data ([`RepoPolicy`]) and evaluation is a pure
//! function ([`evaluate_change`]) over a description of a change
//! ([`ChangeSet`]). Nothing here runs git or talks to a provider, so the rules
//! can be tested exhaustively and previewed in the UI. The service layer
//! (`crate::service`) enforces the result at commit, push and pull-request time.
//!
//! Serialization format: JSON. It is the format every other AmericanAI
//! structure already uses (database JSON columns, IPC to the desktop UI),
//! `serde_json` is already a dependency, and the commonly used YAML crate for
//! serde is unmaintained. `RepoPolicy::to_json` / `from_json` are the
//! import/export entry points; unknown fields are rejected so a typo in an
//! imported policy cannot silently disable a rule.

mod evaluate;
mod patterns;
mod secrets;

pub use evaluate::{check_push, evaluate_change};
pub(crate) use secrets::SecretExemptions;
pub use secrets::{SecretFinding, shannon_entropy};

use crate::error::{GitError, GitResult};
use crate::local::{ChangeKind, Diff, parse_patch};
use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    /// Does not block the operation, but is shown and may require human review.
    Warning,
    /// Blocks the operation.
    #[default]
    Error,
}

/// How a keyword rule's pattern is matched against added lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    /// Anywhere in the line.
    #[default]
    Substring,
    /// Only when not adjacent to other identifier characters (`[A-Za-z0-9_]`).
    WholeWord,
    /// `pattern` is a regular expression.
    Regex,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeywordRule {
    pub pattern: String,
    #[serde(default)]
    pub mode: MatchMode,
    #[serde(default)]
    pub case_sensitive: bool,
    /// Only check files matching these globs (empty = all files).
    #[serde(default)]
    pub include_paths: Vec<String>,
    /// Never check files matching these globs, so legitimate files (docs,
    /// fixtures, the policy file itself) are not blocked.
    #[serde(default)]
    pub exclude_paths: Vec<String>,
    #[serde(default)]
    pub severity: Severity,
    /// Shown instead of the generic message.
    #[serde(default)]
    pub message: Option<String>,
}

impl KeywordRule {
    pub fn substring(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
            mode: MatchMode::Substring,
            case_sensitive: false,
            include_paths: Vec::new(),
            exclude_paths: Vec::new(),
            severity: Severity::Error,
            message: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomSecretPattern {
    pub name: String,
    pub regex: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecretDetection {
    pub enabled: bool,
    /// Regular expressions; a finding whose matched text or whole line matches
    /// one of them is ignored (documented example keys, test fixtures).
    pub allowlist: Vec<String>,
    /// Files never scanned.
    pub exclude_paths: Vec<String>,
    /// Minimum Shannon entropy (bits per character) for the generic
    /// `secret = "…"` rule. Higher = fewer false positives.
    pub min_entropy: f64,
    /// Additional organisation-specific credential formats.
    pub custom_patterns: Vec<CustomSecretPattern>,
}

impl Default for SecretDetection {
    fn default() -> Self {
        Self {
            enabled: true,
            allowlist: Vec::new(),
            exclude_paths: Vec::new(),
            min_entropy: 3.5,
            custom_patterns: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DependencyPolicy {
    /// Package names (globs allowed, e.g. `@evil/*`) that may not be added to
    /// `Cargo.toml` or `package.json`.
    pub blocked_packages: Vec<String>,
}

/// The policy of one connected repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RepoPolicy {
    /// Branch globs (`main`, `release/*`) that agents may not commit or push to directly.
    pub protected_branches: Vec<String>,
    /// Permit direct commits/pushes to protected branches. Off by default.
    pub allow_direct_push: bool,
    /// Permit `--force-with-lease` pushes to unprotected branches. Protected
    /// branches can never be force-pushed.
    pub allow_force_push: bool,
    /// Permit merging without a human pressing the button. Even when true, a
    /// merge only happens when every requirement in `MergeReadiness` holds.
    pub allow_automatic_merge: bool,
    /// When non-empty, changes are only allowed under these path globs.
    pub allowed_paths: Vec<String>,
    /// Path globs that may never be touched.
    pub blocked_paths: Vec<String>,
    /// File-name globs (matched against the last path component) that may never be touched.
    pub blocked_filenames: Vec<String>,
    /// Path globs whose changes are allowed but always need human review.
    pub sensitive_files: Vec<String>,
    pub blocked_keywords: Vec<KeywordRule>,
    pub secret_detection: SecretDetection,
    pub dependencies: DependencyPolicy,
    /// A pull request that changes source code must also change tests.
    pub require_tests: bool,
    /// What counts as a test file for `require_tests`.
    pub test_paths: Vec<String>,
    pub require_code_review: bool,
    /// Approving reviews needed before a merge (at least 1 when `require_code_review`).
    pub required_reviewers: u32,
    /// Check / status names that must be green before a merge.
    pub required_checks: Vec<String>,
    pub max_changed_files: Option<u32>,
    /// Added plus deleted lines.
    pub max_changed_lines: Option<u32>,
}

impl Default for RepoPolicy {
    /// Conservative defaults: protected main branches, no direct or forced
    /// pushes, no automatic merge, review required, secrets scanned.
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Self {
            protected_branches: s(&["main", "master", "release/*"]),
            allow_direct_push: false,
            allow_force_push: false,
            allow_automatic_merge: false,
            allowed_paths: Vec::new(),
            blocked_paths: s(&[".git/**"]),
            blocked_filenames: s(&[".env", "*.pem", "*.pfx", "*.p12", "id_rsa", "id_ed25519"]),
            sensitive_files: s(&[".github/workflows/**", ".gitlab-ci.yml"]),
            blocked_keywords: Vec::new(),
            secret_detection: SecretDetection::default(),
            dependencies: DependencyPolicy::default(),
            require_tests: false,
            test_paths: s(&[
                "**/tests/**",
                "**/test/**",
                "**/__tests__/**",
                "*_test.*",
                "*.test.*",
                "*.spec.*",
                "test_*.py",
            ]),
            require_code_review: true,
            required_reviewers: 1,
            required_checks: Vec::new(),
            max_changed_files: None,
            max_changed_lines: None,
        }
    }
}

impl RepoPolicy {
    /// A policy with every restriction off. Intended as a base for tests and
    /// for explicit opt-in configurations, not as a default.
    pub fn permissive() -> Self {
        Self {
            protected_branches: Vec::new(),
            allow_direct_push: true,
            allow_force_push: false,
            allow_automatic_merge: false,
            blocked_paths: Vec::new(),
            blocked_filenames: Vec::new(),
            sensitive_files: Vec::new(),
            secret_detection: SecretDetection {
                enabled: false,
                ..SecretDetection::default()
            },
            require_code_review: false,
            required_reviewers: 0,
            ..Self::default()
        }
    }

    pub fn to_json(&self) -> GitResult<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Import a policy. Unknown fields and invalid patterns are errors.
    pub fn from_json(json: &str) -> GitResult<Self> {
        let policy: Self = serde_json::from_str(json)
            .map_err(|e| GitError::invalid(format!("repository policy: {e}")))?;
        policy.validate()?;
        Ok(policy)
    }

    /// Check that every glob and regular expression compiles.
    pub fn validate(&self) -> GitResult<()> {
        let errors = evaluate::Compiled::new(self).errors;
        if errors.is_empty() {
            Ok(())
        } else {
            Err(GitError::invalid(format!(
                "repository policy: {}",
                errors.join("; ")
            )))
        }
    }

    /// Whether `branch` matches a protected-branch pattern.
    pub fn is_protected(&self, branch: &str) -> bool {
        let mut errors = Vec::new();
        let matcher = patterns::BranchMatcher::new(&self.protected_branches, &mut errors);
        // An uncompilable pattern protects everything: fail closed.
        !errors.is_empty() || matcher.is_match(branch)
    }

    /// Approving reviews needed before a merge under this policy.
    pub fn approvals_needed(&self) -> u32 {
        if self.require_code_review {
            self.required_reviewers.max(1)
        } else {
            self.required_reviewers
        }
    }
}

/// When a change is being evaluated. Some rules only make sense at one stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Commit,
    Push,
    PullRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedLine {
    /// 1-based line number in the new file.
    pub line: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    /// Previous path for renames/copies.
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    pub added_lines: Vec<AddedLine>,
    pub added: u32,
    pub deleted: u32,
    pub binary: bool,
}

impl FileChange {
    /// A modified text file with the given added lines (numbered from 1).
    pub fn modified(path: impl Into<String>, lines: &[&str]) -> Self {
        let added_lines: Vec<AddedLine> = lines
            .iter()
            .enumerate()
            .map(|(i, t)| AddedLine {
                line: i as u32 + 1,
                text: t.to_string(),
            })
            .collect();
        Self {
            path: path.into(),
            old_path: None,
            kind: ChangeKind::Modified,
            added: added_lines.len() as u32,
            added_lines,
            deleted: 0,
            binary: false,
        }
    }
}

/// A change to evaluate: where it is going and what it contains.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSet {
    pub stage: Stage,
    /// The branch being changed (commit/push) or the PR head branch.
    pub branch: String,
    /// The branch the change is destined for (PR base), when known.
    pub target: Option<String>,
    pub files: Vec<FileChange>,
    /// The diff was too large to inspect completely. Evaluation fails closed.
    pub truncated: bool,
}

impl ChangeSet {
    pub fn new(
        stage: Stage,
        branch: impl Into<String>,
        target: Option<String>,
        files: Vec<FileChange>,
    ) -> Self {
        Self {
            stage,
            branch: branch.into(),
            target,
            files,
            truncated: false,
        }
    }

    /// Build from a `git diff` result. Line counts come from the (always
    /// complete) stat; added lines come from the patch.
    pub fn from_diff(
        stage: Stage,
        branch: impl Into<String>,
        target: Option<String>,
        diff: &Diff,
    ) -> Self {
        let mut files: Vec<FileChange> = parse_patch(&diff.patch)
            .into_iter()
            .map(|f| FileChange {
                path: f.path,
                old_path: f.old_path,
                kind: f.kind,
                added_lines: f
                    .added_lines
                    .into_iter()
                    .map(|(line, text)| AddedLine { line, text })
                    .collect(),
                added: f.added,
                deleted: f.deleted,
                binary: f.binary,
            })
            .collect();
        for stat in &diff.stat {
            match files.iter_mut().find(|f| f.path == stat.path) {
                Some(f) => {
                    f.added = stat.added;
                    f.deleted = stat.deleted;
                    f.binary |= stat.binary;
                }
                // Present in the stat but cut from the patch: still counts as changed.
                None => files.push(FileChange {
                    path: stat.path.clone(),
                    old_path: stat.old_path.clone(),
                    kind: ChangeKind::Modified,
                    added_lines: Vec::new(),
                    added: stat.added,
                    deleted: stat.deleted,
                    binary: stat.binary,
                }),
            }
        }
        Self {
            stage,
            branch: branch.into(),
            target,
            files,
            truncated: diff.patch_truncated,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    ProtectedBranch,
    ForcePush,
    AllowedPaths,
    BlockedPath,
    BlockedFilename,
    SensitiveFile,
    BlockedKeyword,
    SecretDetected,
    BlockedDependency,
    RequireTests,
    MaxChangedFiles,
    MaxChangedLines,
    /// The diff could not be inspected completely.
    DiffTooLarge,
    /// The policy itself contains an invalid pattern; evaluation fails closed.
    InvalidPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Violation {
    pub rule: Rule,
    pub severity: Severity,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyReport {
    pub violations: Vec<Violation>,
    /// No violation of severity `Error`.
    pub allowed: bool,
    /// The change touches sensitive files (or otherwise warrants review): it
    /// may proceed as a pull request but must not be merged without a human approval.
    pub requires_review: bool,
}

impl PolicyReport {
    pub(crate) fn from_violations(violations: Vec<Violation>) -> Self {
        let allowed = !violations.iter().any(|v| v.severity == Severity::Error);
        let requires_review = violations.iter().any(|v| v.rule == Rule::SensitiveFile);
        Self {
            violations,
            allowed,
            requires_review,
        }
    }

    /// A report with no findings.
    pub fn clean() -> Self {
        Self {
            violations: Vec::new(),
            allowed: true,
            requires_review: false,
        }
    }

    pub fn errors(&self) -> impl Iterator<Item = &Violation> {
        self.violations
            .iter()
            .filter(|v| v.severity == Severity::Error)
    }

    /// One line for logs and error messages.
    pub fn summary(&self) -> String {
        let errors: Vec<&Violation> = self.errors().collect();
        match errors.as_slice() {
            [] => "no blocking violations".to_string(),
            [first, rest @ ..] => {
                let place = first
                    .path
                    .as_deref()
                    .map(|p| format!(" ({p})"))
                    .unwrap_or_default();
                let more = if rest.is_empty() {
                    String::new()
                } else {
                    format!(" (+{} more)", rest.len())
                };
                format!("{}{place}{more}", first.message)
            }
        }
    }
}
