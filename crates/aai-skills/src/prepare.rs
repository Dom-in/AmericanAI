//! Turning an ingested staging tree into a described package.
//!
//! Runs on a private copy of the content (see `ingest`), synchronously, and
//! touches nothing else. Output: the manifest (read or inferred), the file
//! inventory and content hash, the parsed skills and the signature outcome.

use crate::error::{SkillError, SkillResult};
use crate::inventory::{FileEntry, FileKind, content_hash, inventory, sha256_hex};
use crate::limits::Limits;
use crate::manifest::{
    Contents, LOCAL_PREFIX, MANIFEST_FILE, MANIFEST_FORMAT, PackageManifest, Permissions,
};
use crate::model::{PackageDiff, PackageVersion, SkillInfo, SkillRef};
use crate::paths::{normalize_relative, read_within};
use crate::scan::{Finding, FindingKind, Severity};
use crate::signature::{SIGNATURE_FILE, SignatureRecord, SignatureVerifier, check_signature};
use crate::skill::{ParseMode, ParsedSkill, SKILL_FILE, files_of, parse_skill_in};
use semver::{BuildMetadata, Version};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

mod diff;
pub(crate) use diff::compute_diff;

const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 16 * 1024;

/// A package described and ready to be moved into place.
pub(crate) struct Prepared {
    /// Directory holding the package root, somewhere under the scratch directory.
    pub root: PathBuf,
    pub manifest: PackageManifest,
    pub inferred: bool,
    pub files: Vec<FileEntry>,
    pub content_hash: String,
    /// `(directory inside the package, parsed skill)`.
    pub skills: Vec<(String, ParsedSkill)>,
    pub signature: SignatureRecord,
    /// Findings from ingest, with paths re-based onto the package root.
    pub findings: Vec<Finding>,
}

impl Prepared {
    pub fn skill_infos(&self) -> Vec<SkillInfo> {
        skill_infos(&self.manifest, &self.skills)
    }
}

pub(crate) fn skill_infos(
    manifest: &PackageManifest,
    skills: &[(String, ParsedSkill)],
) -> Vec<SkillInfo> {
    skills
        .iter()
        .map(|(rel_dir, parsed)| SkillInfo {
            skill: SkillRef::new(&manifest.id, &parsed.meta.name),
            version: manifest.version.clone(),
            description: parsed.meta.description.clone(),
            rel_dir: rel_dir.clone(),
            license: parsed.meta.license.clone(),
            compatibility: parsed.meta.compatibility.clone(),
            metadata: parsed.meta.metadata.clone(),
            allowed_tools: parsed.meta.allowed_tools.clone(),
            body_tokens: crate::catalog::estimate_tokens(&parsed.body) as u64,
        })
        .collect()
}

fn has_file(dir: &Path, name: &str) -> bool {
    fs::read_dir(dir)
        .map(|rd| {
            rd.flatten().any(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
                    && e.file_type().is_ok_and(|t| t.is_file())
            })
        })
        .unwrap_or(false)
}

/// Whether a directory looks like a package (manifest) or a bare skill (`SKILL.md`).
pub(crate) fn looks_like_package(dir: &Path) -> bool {
    has_file(dir, MANIFEST_FILE) || has_file(dir, SKILL_FILE)
}

/// If `dir` is only a wrapper around one directory (the usual shape of a zip
/// made by compressing a folder), return that inner directory and its name.
fn single_wrapper(dir: &Path) -> Option<(PathBuf, String)> {
    let mut entries = fs::read_dir(dir).ok()?.flatten();
    let first = entries.next()?;
    if entries.next().is_some() || !first.file_type().ok()?.is_dir() {
        return None;
    }
    Some((first.path(), first.file_name().to_str()?.to_string()))
}

/// Describe the content ingested into `content`. `scratch` is the private
/// parent directory, used when a bare skill has to be re-homed. `dir_hint` is
/// the original folder name, used only for the name-matches-directory check.
pub(crate) fn prepare(
    scratch: &Path,
    content: &Path,
    dir_hint: Option<&str>,
    mut findings: Vec<Finding>,
    limits: &Limits,
    verifier: &dyn SignatureVerifier,
) -> SkillResult<Prepared> {
    let mut root = content.to_path_buf();
    let mut hint = dir_hint.map(str::to_string);
    if !looks_like_package(&root)
        && let Some((inner, name)) = single_wrapper(&root)
    {
        let prefix = format!("{name}/");
        for f in &mut findings {
            if let Some(file) = &f.file
                && let Some(rest) = file.strip_prefix(&prefix)
            {
                f.file = Some(rest.to_string());
            }
        }
        root = inner;
        hint = Some(name);
    }

    if has_file(&root, MANIFEST_FILE) {
        prepare_manifest_package(root, findings, limits, verifier)
    } else if has_file(&root, SKILL_FILE) {
        prepare_bare_skill(scratch, root, hint.as_deref(), findings, limits)
    } else {
        Err(SkillError::InvalidManifest(format!(
            "this is neither a package nor a skill: no {MANIFEST_FILE} and no {SKILL_FILE} at its root"
        )))
    }
}

/// Parse the skills a manifest declares and check that every declared file exists.
pub(crate) fn parse_declared(
    root: &Path,
    manifest: &PackageManifest,
    files: &[FileEntry],
    limits: &Limits,
) -> SkillResult<Vec<(String, ParsedSkill)>> {
    let mut skills = Vec::new();
    let mut names = BTreeSet::new();
    for dir in &manifest.contents.skills {
        let dir_name = dir.rsplit('/').next();
        let parsed = parse_skill_in(root, dir, files, ParseMode::Compatible, dir_name, limits)?;
        if !names.insert(parsed.meta.name.clone()) {
            return Err(SkillError::InvalidManifest(format!(
                "the package contains two skills named {:?}",
                parsed.meta.name
            )));
        }
        skills.push((dir.clone(), parsed));
    }
    for (_, path) in manifest.contents.files() {
        if !files.iter().any(|f| f.path == path) {
            return Err(SkillError::InvalidManifest(format!(
                "contents lists {path:?} but the package has no such file"
            )));
        }
    }
    Ok(skills)
}

fn prepare_manifest_package(
    root: PathBuf,
    findings: Vec<Finding>,
    limits: &Limits,
    verifier: &dyn SignatureVerifier,
) -> SkillResult<Prepared> {
    let files = inventory(&root, limits)?;
    if !files.iter().any(|f| f.path == MANIFEST_FILE) {
        return Err(SkillError::InvalidManifest(format!(
            "the manifest must be named exactly {MANIFEST_FILE}"
        )));
    }
    let bytes = read_within(&root, MANIFEST_FILE, MAX_MANIFEST_BYTES)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| SkillError::InvalidManifest(format!("{MANIFEST_FILE} is not valid UTF-8")))?;
    let manifest = PackageManifest::parse(&text)?;
    let skills = parse_declared(&root, &manifest, &files, limits)?;
    let hash = content_hash(&files);
    let signature = if files.iter().any(|f| f.path == SIGNATURE_FILE) {
        let sig = read_within(&root, SIGNATURE_FILE, MAX_SIGNATURE_BYTES)?;
        check_signature(verifier, Some(&sig), &manifest.id, &manifest.version, &hash)
    } else {
        SignatureRecord::unsigned()
    };
    Ok(Prepared {
        root,
        manifest,
        inferred: false,
        files,
        content_hash: hash,
        skills,
        signature,
        findings,
    })
}

/// Read `1`, `1.2` or `1.2.3` as a semantic version.
fn lenient_version(text: &str) -> Option<Version> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    Version::parse(text)
        .ok()
        .or_else(|| Version::parse(&format!("{text}.0")).ok())
        .or_else(|| Version::parse(&format!("{text}.0.0")).ok())
}

/// `metadata.network-hosts` of a bare skill as requested hosts. Entries that are
/// not host names are left out and reported.
fn inferred_hosts(
    metadata: &BTreeMap<String, String>,
    findings: &mut Vec<Finding>,
    dir_name: &str,
) -> BTreeSet<String> {
    let raw = metadata
        .get("network-hosts")
        .map(String::as_str)
        .unwrap_or_default();
    let mut hosts = BTreeSet::new();
    for item in raw.split(|c: char| c == ',' || c.is_whitespace()) {
        let host = item.trim().to_ascii_lowercase();
        if host.is_empty() {
            continue;
        }
        if crate::manifest::valid_host(&host) {
            hosts.insert(host);
        } else {
            findings.push(Finding::new(
                Severity::Low,
                FindingKind::PermissionMismatch,
                Some(&format!("{dir_name}/{SKILL_FILE}")),
                format!("metadata.network-hosts names {item:?}, which is not a host name; it is not requested"),
            ));
        }
    }
    hosts
}

/// A bare skill folder becomes a single-skill package with inferred metadata.
///
/// The package id is `local.<skill name>`. The version is the skill's
/// `metadata.version` when it has one (else `0.0.0`), always suffixed with
/// build metadata derived from the content hash: bare folders carry no
/// reliable version, and this way changed content is always a distinct
/// version that goes back through review instead of colliding with the
/// approved one.
fn prepare_bare_skill(
    scratch: &Path,
    root: PathBuf,
    hint: Option<&str>,
    mut findings: Vec<Finding>,
    limits: &Limits,
) -> SkillResult<Prepared> {
    let files = inventory(&root, limits)?;
    let parsed = parse_skill_in(&root, "", &files, ParseMode::Compatible, hint, limits)?;
    let name = parsed.meta.name.clone();
    // The skill name becomes its directory name inside the package.
    let dir_name = match normalize_relative(&name) {
        Ok(n) if !n.contains('/') => n,
        _ => {
            return Err(SkillError::InvalidSkill {
                path: SKILL_FILE.into(),
                diagnostics: vec![crate::skill::Diagnostic {
                    level: crate::skill::DiagnosticLevel::Error,
                    line: None,
                    field: Some("name".into()),
                    message: format!("{name:?} cannot be used as a directory name on this system"),
                }],
            });
        }
    };
    let package_root = scratch.join("package");
    fs::create_dir_all(&package_root)
        .map_err(|e| SkillError::io("creating the package directory", e))?;
    fs::rename(&root, package_root.join(&dir_name))
        .map_err(|e| SkillError::io("arranging the skill directory", e))?;
    let files = inventory(&package_root, limits)?;
    let hash = content_hash(&files);

    let prefix = format!("{dir_name}/");
    for f in &mut findings {
        if let Some(file) = &f.file {
            f.file = Some(format!("{prefix}{file}"));
        }
    }

    let id = if crate::manifest::validate_package_id(&format!("{LOCAL_PREFIX}{name}")).is_ok() {
        format!("{LOCAL_PREFIX}{name}")
    } else {
        format!("{LOCAL_PREFIX}skill-{}", &sha256_hex(name.as_bytes())[..12])
    };
    let mut version = parsed
        .meta
        .metadata
        .get("version")
        .and_then(|v| lenient_version(v))
        .unwrap_or_else(|| Version::new(0, 0, 0));
    version.build = BuildMetadata::new(&format!("sha.{}", &hash[..12])).map_err(|e| {
        SkillError::Invalid(format!("could not derive a version for the skill: {e}"))
    })?;
    let has_scripts = files_of(&files, &dir_name)
        .iter()
        .any(|f| f.kind == FileKind::Script);
    let clip = |s: &str, max: usize| -> String {
        s.chars().filter(|c| !c.is_control()).take(max).collect()
    };
    let mut manifest = PackageManifest {
        format: MANIFEST_FORMAT,
        id,
        name: name.clone(),
        version: version.to_string(),
        publisher: parsed
            .meta
            .metadata
            .get("author")
            .map(|a| clip(a, 100))
            .filter(|a| !a.trim().is_empty())
            .unwrap_or_else(|| "unknown (skill folder without a manifest)".to_string()),
        license: parsed
            .meta
            .license
            .as_deref()
            .map(|l| clip(l, 100))
            .filter(|l| !l.trim().is_empty())
            .unwrap_or_else(|| "unspecified".to_string()),
        description: clip(&parsed.meta.description, 2000),
        homepage: None,
        contents: Contents {
            skills: vec![dir_name.clone()],
            ..Contents::default()
        },
        permissions: Permissions {
            tools: parsed
                .meta
                .allowed_tools
                .iter()
                .filter(|t| t.len() <= 200 && !t.chars().any(char::is_control))
                .cloned()
                .collect(),
            // The hosts the skill names are what it asks to reach: they are
            // requested like tools, shown in review, and only what the owner
            // grants is enforced at run time.
            network_hosts: inferred_hosts(&parsed.meta.metadata, &mut findings, &dir_name),
            scripts: has_scripts,
            ..Permissions::default()
        },
    };
    manifest.normalize_and_validate()?;
    Ok(Prepared {
        root: package_root,
        manifest,
        inferred: true,
        files,
        content_hash: hash,
        skills: vec![(dir_name, parsed)],
        signature: SignatureRecord::unsigned(),
        findings,
    })
}

/// Whether `offered` should be announced as an update over the installed `have`.
///
/// Semantic-version precedence decides (build metadata is ignored, as the
/// semver specification requires). One exception: versions inferred for bare
/// skill folders carry a `+sha.<hash>` suffix, and for those a different hash
/// at the same precedence means the content changed.
pub(crate) fn offers_update(have: &str, offered: &str) -> bool {
    let (Ok(h), Ok(o)) = (Version::parse(have), Version::parse(offered)) else {
        return false;
    };
    match o.cmp_precedence(&h) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Equal => have != offered && o.build.as_str().starts_with("sha."),
        std::cmp::Ordering::Less => false,
    }
}

/// Describe how an installed tree differs from the inventory that was approved.
pub(crate) fn describe_drift(approved: &[FileEntry], actual: &[FileEntry]) -> String {
    let a: BTreeMap<&str, &str> = approved
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    let b: BTreeMap<&str, &str> = actual
        .iter()
        .map(|f| (f.path.as_str(), f.sha256.as_str()))
        .collect();
    let list = |v: Vec<&str>| {
        let shown: Vec<&str> = v.iter().take(5).copied().collect();
        format!(
            "{}{}",
            shown.join(", "),
            if v.len() > 5 {
                format!(" and {} more", v.len() - 5)
            } else {
                String::new()
            }
        )
    };
    let changed: Vec<&str> = b
        .iter()
        .filter(|(p, h)| a.get(*p).is_some_and(|x| x != *h))
        .map(|(p, _)| *p)
        .collect();
    let added: Vec<&str> = b.keys().filter(|p| !a.contains_key(*p)).copied().collect();
    let removed: Vec<&str> = a.keys().filter(|p| !b.contains_key(*p)).copied().collect();
    let mut parts = Vec::new();
    if !changed.is_empty() {
        parts.push(format!("changed: {}", list(changed)));
    }
    if !added.is_empty() {
        parts.push(format!("added: {}", list(added)));
    }
    if !removed.is_empty() {
        parts.push(format!("removed: {}", list(removed)));
    }
    if parts.is_empty() {
        "content hash mismatch".to_string()
    } else {
        parts.join("; ")
    }
}

#[cfg(test)]
#[path = "prepare_tests.rs"]
mod tests;
