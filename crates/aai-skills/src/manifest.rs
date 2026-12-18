//! The package manifest (`aai-package.toml`) and the permission vocabulary.
//!
//! A package is a folder or zip whose root holds this manifest. It declares
//! what the package *is* (id, version, publisher), what it *contains* (skills
//! and template files) and what it *asks for* (permissions). Nothing in a
//! manifest grants anything: it is a request shown to the user, and the
//! user's answer is stored separately at approval time.

use crate::error::{SkillError, SkillResult};
use crate::paths::{is_windows_device_name, normalize_relative};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// File name of the manifest at the package root.
pub const MANIFEST_FILE: &str = "aai-package.toml";
/// The only manifest format version this build understands.
pub const MANIFEST_FORMAT: u32 = 1;
/// Package ids under this prefix are reserved for content shipped inside the application.
pub const FIRST_PARTY_PREFIX: &str = "americanai.";
/// Prefix of ids inferred for bare skill folders that have no manifest.
pub const LOCAL_PREFIX: &str = "local.";

const MAX_ID_CHARS: usize = 100;
const MAX_NAME_CHARS: usize = 100;
/// Versions become directory names.
const MAX_VERSION_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 2000;
const MAX_CONTENT_ENTRIES: usize = 500;
const MAX_PERMISSION_ENTRIES: usize = 200;

/// How a filesystem scope may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FsAccess {
    Read,
    Write,
}

/// A filesystem area a package wants to touch. `path` is a label the tool
/// layer interprets (for example `workspace` or `workspace/docs`); this crate
/// stores and compares it but never resolves it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FsScope {
    pub path: String,
    pub access: FsAccess,
}

/// A set of permissions: requested by a package, or granted by the user.
///
/// Sets are ordered so that hashing, diffing and display are deterministic.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    /// Tool names or patterns, in whatever vocabulary the tool layer uses (`fs.read`, `Bash(git:*)`).
    #[serde(default)]
    pub tools: BTreeSet<String>,
    /// Hosts the contents want to reach. Lowercase host names; `*.example.com` for subdomains.
    #[serde(default)]
    pub network_hosts: BTreeSet<String>,
    #[serde(default)]
    pub filesystem: BTreeSet<FsScope>,
    /// Whether the package ships scripts it expects to have run.
    #[serde(default)]
    pub scripts: bool,
}

impl Permissions {
    /// The empty set: no tools, no network, no filesystem, no scripts.
    pub fn none() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
            && self.network_hosts.is_empty()
            && self.filesystem.is_empty()
            && !self.scripts
    }

    /// Whether every permission in `self` is also in `other`.
    pub fn is_subset_of(&self, other: &Permissions) -> bool {
        self.minus(other).is_empty()
    }

    /// What `self` has that `other` does not.
    pub fn minus(&self, other: &Permissions) -> Permissions {
        Permissions {
            tools: self.tools.difference(&other.tools).cloned().collect(),
            network_hosts: self
                .network_hosts
                .difference(&other.network_hosts)
                .cloned()
                .collect(),
            filesystem: self
                .filesystem
                .difference(&other.filesystem)
                .cloned()
                .collect(),
            scripts: self.scripts && !other.scripts,
        }
    }

    /// Short human-readable listing, for error messages and diff summaries.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.tools.is_empty() {
            parts.push(format!(
                "tools [{}]",
                self.tools.iter().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        if !self.network_hosts.is_empty() {
            parts.push(format!(
                "network [{}]",
                self.network_hosts
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !self.filesystem.is_empty() {
            let fs: Vec<String> = self
                .filesystem
                .iter()
                .map(|s| {
                    format!(
                        "{} ({})",
                        s.path,
                        if s.access == FsAccess::Read {
                            "read"
                        } else {
                            "write"
                        }
                    )
                })
                .collect();
            parts.push(format!("filesystem [{}]", fs.join(", ")));
        }
        if self.scripts {
            parts.push("scripts".to_string());
        }
        if parts.is_empty() {
            "nothing".to_string()
        } else {
            parts.join("; ")
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let total = self.tools.len() + self.network_hosts.len() + self.filesystem.len();
        if total > MAX_PERMISSION_ENTRIES {
            return Err(format!(
                "permissions list {total} entries; the limit is {MAX_PERMISSION_ENTRIES}"
            ));
        }
        for tool in &self.tools {
            if tool.trim().is_empty()
                || tool.len() > 200
                || tool.chars().any(char::is_control)
                || tool.trim() != tool
            {
                return Err(format!(
                    "permissions.tools: {tool:?} is not a valid tool name"
                ));
            }
        }
        for host in &self.network_hosts {
            if !valid_host(host) {
                return Err(format!(
                    "permissions.network_hosts: {host:?} is not a host name (use `example.com`, `*.example.com` or `*`; no scheme, port or path)"
                ));
            }
        }
        for scope in &self.filesystem {
            let p = &scope.path;
            if p.trim().is_empty()
                || p.len() > 260
                || p.chars().any(char::is_control)
                || p.trim() != p
            {
                return Err(format!(
                    "permissions.filesystem: {p:?} is not a valid scope path"
                ));
            }
        }
        Ok(())
    }
}

fn valid_host(host: &str) -> bool {
    if host == "*" {
        return true;
    }
    let rest = host.strip_prefix("*.").unwrap_or(host);
    !rest.is_empty()
        && rest.len() <= 253
        && rest.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
}

/// What a package contains. Every entry is a path relative to the package root.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contents {
    /// Directories each holding a `SKILL.md` (Agent Skills format).
    #[serde(default)]
    pub skills: Vec<String>,
    /// JSON files, one role template each. Opaque to this crate.
    #[serde(default)]
    pub role_templates: Vec<String>,
    /// JSON files, one company template each. Opaque to this crate.
    #[serde(default)]
    pub company_templates: Vec<String>,
    /// JSON files, one workflow template each. Opaque to this crate.
    #[serde(default)]
    pub workflow_templates: Vec<String>,
    /// Prompt packs: Markdown, text or JSON files.
    #[serde(default)]
    pub prompt_packs: Vec<String>,
}

/// Kind of a non-skill content file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentKind {
    RoleTemplate,
    CompanyTemplate,
    WorkflowTemplate,
    PromptPack,
}

impl Contents {
    /// The declared non-skill files with their kinds, in manifest order.
    pub fn files(&self) -> Vec<(ContentKind, &str)> {
        let mut out = Vec::new();
        for (kind, list) in [
            (ContentKind::RoleTemplate, &self.role_templates),
            (ContentKind::CompanyTemplate, &self.company_templates),
            (ContentKind::WorkflowTemplate, &self.workflow_templates),
            (ContentKind::PromptPack, &self.prompt_packs),
        ] {
            out.extend(list.iter().map(|p| (kind, p.as_str())));
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.skills.is_empty() && self.files().is_empty()
    }
}

/// The parsed, validated manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageManifest {
    /// Manifest format version; must be [`MANIFEST_FORMAT`].
    pub format: u32,
    /// Stable identifier, e.g. `acme.code-tools`. Lowercase letters, digits, `.`, `-`, `_`.
    pub id: String,
    pub name: String,
    /// Semantic version.
    pub version: String,
    /// Who publishes the package. Self-declared: unverified unless a signature
    /// checks out against a key the user trusts.
    pub publisher: String,
    /// Licence of the package contents (SPDX identifier or free text).
    pub license: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default)]
    pub contents: Contents,
    /// Permissions the package requests. A request, never a grant.
    #[serde(default)]
    pub permissions: Permissions,
}

impl PackageManifest {
    /// Parse and validate manifest text.
    pub fn parse(text: &str) -> SkillResult<Self> {
        let mut manifest: PackageManifest = toml::from_str(text).map_err(|e| {
            let at = e.span().map(|s| {
                format!(
                    " (line {})",
                    text[..s.start.min(text.len())].matches('\n').count() + 1
                )
            });
            SkillError::InvalidManifest(format!("{}{}", e.message(), at.unwrap_or_default()))
        })?;
        manifest.normalize_and_validate()?;
        Ok(manifest)
    }

    /// The parsed semantic version.
    pub fn semver(&self) -> SkillResult<Version> {
        Version::parse(&self.version).map_err(|e| {
            SkillError::InvalidManifest(format!(
                "version {:?} is not a semantic version: {e}",
                self.version
            ))
        })
    }

    /// Canonicalise content paths and check every field. Used for parsed and inferred manifests alike.
    pub(crate) fn normalize_and_validate(&mut self) -> SkillResult<()> {
        let bad = |m: String| Err(SkillError::InvalidManifest(m));
        if self.format != MANIFEST_FORMAT {
            return bad(format!(
                "format {} is not supported; this build understands format {MANIFEST_FORMAT}",
                self.format
            ));
        }
        if let Err(problem) = validate_package_id(&self.id) {
            return bad(format!("id {:?} {problem}", self.id));
        }
        self.semver()?;
        if self.version.len() > MAX_VERSION_CHARS {
            return bad(format!(
                "version is longer than {MAX_VERSION_CHARS} characters"
            ));
        }
        for (field, value, max) in [
            ("name", &self.name, MAX_NAME_CHARS),
            ("publisher", &self.publisher, MAX_NAME_CHARS),
            ("license", &self.license, MAX_NAME_CHARS),
            ("description", &self.description, MAX_DESCRIPTION_CHARS),
        ] {
            if value.trim().is_empty() {
                return bad(format!("{field} must not be empty"));
            }
            if value.chars().count() > max {
                return bad(format!("{field} is longer than {max} characters"));
            }
            if value.chars().any(|c| c.is_control() && c != '\n') {
                return bad(format!("{field} contains control characters"));
            }
        }
        let mut seen = BTreeSet::new();
        let mut total = 0usize;
        for (label, list) in [
            ("contents.skills", &mut self.contents.skills),
            ("contents.role_templates", &mut self.contents.role_templates),
            (
                "contents.company_templates",
                &mut self.contents.company_templates,
            ),
            (
                "contents.workflow_templates",
                &mut self.contents.workflow_templates,
            ),
            ("contents.prompt_packs", &mut self.contents.prompt_packs),
        ] {
            for path in list.iter_mut() {
                let normal = match normalize_relative(path) {
                    Ok(n) => n,
                    Err(reason) => {
                        return bad(format!("{label}: path {path:?} rejected: {reason}"));
                    }
                };
                if !seen.insert(normal.to_lowercase()) {
                    return bad(format!("{label}: {normal:?} is listed more than once"));
                }
                *path = normal;
                total += 1;
            }
        }
        if total > MAX_CONTENT_ENTRIES {
            return bad(format!(
                "contents list {total} entries; the limit is {MAX_CONTENT_ENTRIES}"
            ));
        }
        if self.contents.is_empty() {
            return bad(
                "contents is empty: a package must declare at least one skill or template".into(),
            );
        }
        if let Err(m) = self.permissions.validate() {
            return bad(m);
        }
        Ok(())
    }
}

/// Check a package id. Ids become directory names, so the rules are strict:
/// ASCII lowercase letters and digits, separated by single `.`, `-` or `_`.
pub fn validate_package_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > MAX_ID_CHARS {
        return Err(format!("must be 1-{MAX_ID_CHARS} characters"));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'))
    {
        return Err("may only contain lowercase ASCII letters, digits, '.', '-' and '_'".into());
    }
    let edge = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    if !id.starts_with(edge) || !id.ends_with(edge) {
        return Err("must start and end with a letter or digit".into());
    }
    let bytes = id.as_bytes();
    if bytes
        .windows(2)
        .any(|w| !w[0].is_ascii_alphanumeric() && !w[1].is_ascii_alphanumeric())
    {
        return Err("must not contain two separators in a row".into());
    }
    if is_windows_device_name(id) {
        return Err("is a reserved Windows device name".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
format = 1
id = "acme.code-tools"
name = "Acme code tools"
version = "1.2.0"
publisher = "Acme Ltd"
license = "MIT"
description = "Review helpers."

[contents]
skills = ["skills/code-review", "./skills\\triage"]
role_templates = ["roles/reviewer.json"]
prompt_packs = ["prompts/pack.md"]

[permissions]
tools = ["fs.read", "Bash(git:*)"]
network_hosts = ["api.github.com", "*.example.com"]
scripts = true

[[permissions.filesystem]]
path = "workspace"
access = "read"
"#;

    #[test]
    fn parses_a_full_manifest_and_normalises_paths() {
        let m = PackageManifest::parse(FULL).unwrap();
        assert_eq!(m.id, "acme.code-tools");
        assert_eq!(m.semver().unwrap(), Version::new(1, 2, 0));
        assert_eq!(m.contents.skills, ["skills/code-review", "skills/triage"]);
        assert_eq!(m.contents.files().len(), 2);
        assert!(m.permissions.scripts);
        assert!(m.permissions.tools.contains("Bash(git:*)"));
        assert_eq!(
            m.permissions.filesystem.iter().next().unwrap().access,
            FsAccess::Read
        );
    }

    fn rejected(replace: (&str, &str)) -> String {
        let text = FULL.replace(replace.0, replace.1);
        assert_ne!(text, FULL, "replacement {replace:?} did not apply");
        PackageManifest::parse(&text)
            .expect_err("manifest should be rejected")
            .to_string()
    }

    #[test]
    fn rejects_invalid_manifests_with_reasons() {
        assert!(rejected(("format = 1", "format = 2")).contains("format 2 is not supported"));
        assert!(rejected(("acme.code-tools", "Acme Tools")).contains("lowercase ASCII"));
        assert!(rejected(("acme.code-tools", "acme..tools")).contains("two separators"));
        assert!(rejected(("acme.code-tools", "nul")).contains("reserved Windows device name"));
        assert!(rejected(("1.2.0", "1.2")).contains("not a semantic version"));
        assert!(rejected(("skills/code-review", "../outside")).contains("'..' is not allowed"));
        assert!(rejected(("skills/code-review", "C:/skills")).contains("drive letters"));
        assert!(
            rejected(("./skills\\\\triage", "skills/code-review"))
                .contains("listed more than once")
        );
        assert!(
            rejected(("api.github.com", "https://api.github.com/x")).contains("not a host name")
        );
        assert!(
            rejected(("publisher = \"Acme Ltd\"", "publisher = \"\""))
                .contains("publisher must not be empty")
        );
        assert!(
            rejected(("scripts = true", "scripts = true\nroot = true")).contains("unknown field")
        );
        assert!(rejected(("license = \"MIT\"", "")).contains("license"));
        let e = rejected(("version = \"1.2.0\"", "version = "));
        assert!(e.contains("line"), "{e}");
    }

    #[test]
    fn a_package_must_contain_something() {
        let text = "format = 1\nid = \"a\"\nname = \"A\"\nversion = \"1.0.0\"\npublisher = \"p\"\nlicense = \"MIT\"\ndescription = \"d\"\n";
        assert!(
            PackageManifest::parse(text)
                .unwrap_err()
                .to_string()
                .contains("contents is empty")
        );
    }

    #[test]
    fn permission_subset_and_difference() {
        let requested = PackageManifest::parse(FULL).unwrap().permissions;
        let mut granted = Permissions::none();
        assert!(granted.is_subset_of(&requested));
        granted.tools.insert("fs.read".into());
        assert!(granted.is_subset_of(&requested));
        let missing = requested.minus(&granted);
        assert!(
            missing.scripts
                && missing.tools.contains("Bash(git:*)")
                && !missing.tools.contains("fs.read")
        );
        granted.tools.insert("shell.run".into());
        assert!(!granted.is_subset_of(&requested));
        assert_eq!(granted.minus(&requested).describe(), "tools [shell.run]");
        assert_eq!(Permissions::none().describe(), "nothing");
    }
}
