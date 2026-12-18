//! First-party starter skills.
//!
//! A handful of working-practice skills written for AmericanAI ship inside
//! the binary as data. They are installed through the same pipeline as any
//! other package (copy, inventory, scan, integrity hash) and then approved
//! automatically as first-party content, with **no** permissions: they are
//! instructions only and request no tools, network access or scripts.

use super::SkillService;
use super::install::StageOptions;
use crate::error::{SkillError, SkillResult};
use crate::fetch::Fetched;
use crate::inventory::{FileEntry, content_hash, sha256_hex};
use crate::manifest::Permissions;
use crate::model::{Approval, Package, Scope, VersionState};
use serde_json::json;

/// Package id of the built-in starter skills.
pub const BUILTIN_PACKAGE_ID: &str = "americanai.starter-skills";
/// Version of the starter skills embedded in this build. Must match `builtin/aai-package.toml`.
pub const BUILTIN_VERSION: &str = "1.0.0";
/// Recorded as the approver of built-in content.
const BUILTIN_APPROVER: &str = "americanai (built-in, first-party)";

/// `(path inside the package, content)` of every embedded file.
const BUILTIN_FILES: &[(&str, &str)] = &[
    (
        "aai-package.toml",
        include_str!("../../builtin/aai-package.toml"),
    ),
    (
        "acceptance-criteria/SKILL.md",
        include_str!("../../builtin/acceptance-criteria/SKILL.md"),
    ),
    (
        "bug-report-triage/SKILL.md",
        include_str!("../../builtin/bug-report-triage/SKILL.md"),
    ),
    (
        "code-review-checklist/SKILL.md",
        include_str!("../../builtin/code-review-checklist/SKILL.md"),
    ),
    (
        "handover-note/SKILL.md",
        include_str!("../../builtin/handover-note/SKILL.md"),
    ),
    (
        "handover-note/references/template.md",
        include_str!("../../builtin/handover-note/references/template.md"),
    ),
    (
        "research-with-citations/SKILL.md",
        include_str!("../../builtin/research-with-citations/SKILL.md"),
    ),
];

/// Embedded files with line endings normalised, so the content hash does not
/// depend on how the source tree was checked out.
pub(crate) fn builtin_files() -> Vec<(&'static str, String)> {
    BUILTIN_FILES
        .iter()
        .map(|(path, text)| (*path, text.replace("\r\n", "\n")))
        .collect()
}

fn embedded_hash() -> String {
    let entries: Vec<FileEntry> = builtin_files()
        .into_iter()
        .map(|(path, text)| FileEntry {
            path: path.to_string(),
            size: text.len() as u64,
            sha256: sha256_hex(text.as_bytes()),
        })
        .collect();
    content_hash(&entries)
}

impl SkillService {
    /// Install (or repair, or upgrade) the built-in starter skills.
    ///
    /// Safe to call at every start. If the embedded version is already
    /// installed and intact this does nothing. Otherwise — first run, a new
    /// application version with newer skills, or installed files that no
    /// longer match — the embedded content is installed afresh and approved
    /// as first-party with no permissions.
    ///
    /// Each starter skill gets a global "enabled" assignment the first time
    /// it is seen. Assignments the user changed are left alone: a skill the
    /// user disabled stays disabled, and a disabled package stays disabled.
    pub async fn install_builtin_skills(&self) -> SkillResult<Package> {
        let embedded = embedded_hash();
        let existing = self.store.package(BUILTIN_PACKAGE_ID).await?;
        if let Some(pkg) = &existing
            && !pkg.first_party
        {
            return Err(SkillError::Conflict(format!(
                "{BUILTIN_PACKAGE_ID} exists but is not marked first-party"
            )));
        }
        if let Some(row) = self
            .store
            .version(BUILTIN_PACKAGE_ID, BUILTIN_VERSION)
            .await?
        {
            let is_active = existing
                .as_ref()
                .is_some_and(|p| p.active_version.as_deref() == Some(BUILTIN_VERSION));
            let intact = row.version.state == VersionState::Approved
                && is_active
                && row.version.content_hash == embedded
                && self.check_integrity(&row, &embedded).await?.is_ok();
            if intact {
                self.ensure_builtin_assignments().await?;
                return self.package(BUILTIN_PACKAGE_ID).await;
            }
            // Stale, altered on disk, or from a build with different embedded text:
            // the binary is the source of truth for first-party content.
            let reason = format!(
                "built-in skills {BUILTIN_VERSION} did not match this build (state {})",
                row.version.state.as_str()
            );
            self.remove_version_files_and_row(&row).await?;
            if let Some(pkg) = &existing {
                let keep = |v: &Option<String>| v.clone().filter(|v| v != BUILTIN_VERSION);
                self.store
                    .set_package_versions(
                        BUILTIN_PACKAGE_ID,
                        keep(&pkg.active_version).as_deref(),
                        keep(&pkg.previous_version).as_deref(),
                    )
                    .await?;
            }
            self.record(
                "builtin_repaired",
                Some(BUILTIN_PACKAGE_ID),
                Some(BUILTIN_VERSION),
                format!("Reinstalling built-in skills: {reason}"),
                json!({ "reason": reason }),
            )
            .await?;
        }

        // Materialise the embedded files and run them through the ordinary pipeline.
        let scratch = self.new_scratch()?;
        let source = scratch.join("builtin");
        let written = (|| -> SkillResult<()> {
            for (path, text) in builtin_files() {
                let target = source.join(path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| SkillError::io("writing built-in skills", e))?;
                }
                std::fs::write(&target, text)
                    .map_err(|e| SkillError::io("writing built-in skills", e))?;
            }
            Ok(())
        })();
        let staged = match written {
            Ok(()) => {
                let opts = StageOptions {
                    origin: "built into AmericanAI".to_string(),
                    first_party: true,
                    ..StageOptions::default()
                };
                self.stage_fetched(Fetched::Folder(source), opts).await
            }
            Err(e) => Err(e),
        };
        self.discard_scratch(&scratch);
        let staged = staged?;
        if staged.version != BUILTIN_VERSION || staged.package_id != BUILTIN_PACKAGE_ID {
            return Err(SkillError::Invalid(format!(
                "the embedded manifest declares {} {} but this build expects {BUILTIN_PACKAGE_ID} {BUILTIN_VERSION}",
                staged.package_id, staged.version
            )));
        }
        self.approve_inner(
            BUILTIN_PACKAGE_ID,
            BUILTIN_VERSION,
            Approval {
                content_hash: staged.content_hash.clone(),
                granted: Permissions::none(),
                approved_by: BUILTIN_APPROVER.to_string(),
                // Deliberately false: built-in content must scan clean, and a
                // serious finding here should stop the install, not be waved through.
                acknowledge_findings: false,
            },
        )
        .await?;
        self.ensure_builtin_assignments().await?;
        self.package(BUILTIN_PACKAGE_ID).await
    }

    /// Give each built-in skill a global assignment if it has none yet.
    async fn ensure_builtin_assignments(&self) -> SkillResult<()> {
        for info in self
            .store
            .skills_of_version(BUILTIN_PACKAGE_ID, BUILTIN_VERSION)
            .await?
        {
            self.store
                .insert_assignment_if_absent(&info.skill, &Scope::Global, true)
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::PackageManifest;
    use crate::scan::{Severity, scan_text_findings};
    use crate::skill::{ParseMode, parse_skill_md};

    #[test]
    fn embedded_manifest_matches_the_constants_and_requests_nothing() {
        let files = builtin_files();
        let manifest = PackageManifest::parse(
            &files
                .iter()
                .find(|(p, _)| *p == "aai-package.toml")
                .unwrap()
                .1,
        )
        .unwrap();
        assert_eq!(manifest.id, BUILTIN_PACKAGE_ID);
        assert_eq!(manifest.version, BUILTIN_VERSION);
        assert!(manifest.permissions.is_empty());
        let declared: Vec<String> = manifest
            .contents
            .skills
            .iter()
            .map(|s| format!("{s}/SKILL.md"))
            .collect();
        let embedded: Vec<&str> = files
            .iter()
            .map(|(p, _)| *p)
            .filter(|p| p.ends_with("/SKILL.md"))
            .collect();
        assert_eq!(
            declared, embedded,
            "every embedded skill is declared and vice versa"
        );
    }

    #[test]
    fn every_builtin_skill_is_strictly_valid_and_scans_clean() {
        for (path, text) in builtin_files() {
            if let Some(dir) = path.strip_suffix("/SKILL.md") {
                let parsed = parse_skill_md(&text, ParseMode::Strict, Some(dir))
                    .unwrap_or_else(|e| panic!("{path}: {e:?}"));
                assert!(parsed.warnings.is_empty(), "{path}: {:?}", parsed.warnings);
                assert!(
                    parsed.meta.allowed_tools.is_empty(),
                    "{path} must not ask for tools"
                );
                assert!(
                    parsed.meta.description.contains("Use when"),
                    "{path}: the description should say when to use the skill"
                );
                assert!(text.lines().count() < 200, "{path} should stay compact");
            }
            let findings = scan_text_findings(path, &text);
            assert!(
                findings.iter().all(|f| f.severity < Severity::Medium),
                "{path}: {findings:#?}"
            );
        }
    }
}
