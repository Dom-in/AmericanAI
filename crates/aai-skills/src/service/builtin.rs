//! First-party skills (the "AmericanAI Essentials" in the marketplace).
//!
//! Working-practice skills written for AmericanAI ship inside the binary as
//! data. They are installed through the same pipeline as any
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
pub const BUILTIN_VERSION: &str = "1.1.1";
/// Built-in skills every employee gets on first start (a global "enabled"
/// assignment). The other built-ins are installed and approved too, but reach
/// nobody until the owner adds them from the marketplace.
pub const BUILTIN_DEFAULT_ON: &[&str] = &[
    "acceptance-criteria",
    "americasm-expert",
    "bug-report-triage",
    "ci-failure-triage",
    "code-review-checklist",
    "handover-note",
    "issue-to-plan",
    "large-workspace-navigation",
    "lua-resource-review",
    "pull-request-description",
    "rebase-conflict-resolution",
    "research-with-citations",
    "reverse-engineering-report",
    "rust-clippy-and-fmt",
    "token-frugal-working",
    "working-in-americanai",
];
/// Built-in skills shown in the marketplace's Featured row. Only built-ins can
/// be featured: it is an editorial choice by AmericanAI, not a popularity count.
pub const BUILTIN_FEATURED: &[&str] =
    &["working-in-americanai", "meeting-actions", "release-notes"];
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
        "accessibility-review/SKILL.md",
        include_str!("../../builtin/accessibility-review/SKILL.md"),
    ),
    (
        "americasm-expert/SKILL.md",
        include_str!("../../builtin/americasm-expert/SKILL.md"),
    ),
    (
        "americasm-expert/README.md",
        include_str!("../../builtin/americasm-expert/README.md"),
    ),
    (
        "americasm-expert/references/section-index.md",
        include_str!("../../builtin/americasm-expert/references/section-index.md"),
    ),
    (
        "automation-plan/SKILL.md",
        include_str!("../../builtin/automation-plan/SKILL.md"),
    ),
    (
        "bug-report-triage/SKILL.md",
        include_str!("../../builtin/bug-report-triage/SKILL.md"),
    ),
    (
        "ci-failure-triage/SKILL.md",
        include_str!("../../builtin/ci-failure-triage/SKILL.md"),
    ),
    (
        "code-review-checklist/SKILL.md",
        include_str!("../../builtin/code-review-checklist/SKILL.md"),
    ),
    (
        "data-quality-check/SKILL.md",
        include_str!("../../builtin/data-quality-check/SKILL.md"),
    ),
    (
        "decision-record/SKILL.md",
        include_str!("../../builtin/decision-record/SKILL.md"),
    ),
    (
        "email-draft/SKILL.md",
        include_str!("../../builtin/email-draft/SKILL.md"),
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
        "incident-postmortem/SKILL.md",
        include_str!("../../builtin/incident-postmortem/SKILL.md"),
    ),
    (
        "issue-to-plan/SKILL.md",
        include_str!("../../builtin/issue-to-plan/SKILL.md"),
    ),
    (
        "large-workspace-navigation/SKILL.md",
        include_str!("../../builtin/large-workspace-navigation/SKILL.md"),
    ),
    (
        "lua-resource-review/SKILL.md",
        include_str!("../../builtin/lua-resource-review/SKILL.md"),
    ),
    (
        "meeting-actions/SKILL.md",
        include_str!("../../builtin/meeting-actions/SKILL.md"),
    ),
    (
        "project-plan/SKILL.md",
        include_str!("../../builtin/project-plan/SKILL.md"),
    ),
    (
        "pull-request-description/SKILL.md",
        include_str!("../../builtin/pull-request-description/SKILL.md"),
    ),
    (
        "rebase-conflict-resolution/SKILL.md",
        include_str!("../../builtin/rebase-conflict-resolution/SKILL.md"),
    ),
    (
        "refactor-plan/SKILL.md",
        include_str!("../../builtin/refactor-plan/SKILL.md"),
    ),
    (
        "release-notes/SKILL.md",
        include_str!("../../builtin/release-notes/SKILL.md"),
    ),
    (
        "research-with-citations/SKILL.md",
        include_str!("../../builtin/research-with-citations/SKILL.md"),
    ),
    (
        "reverse-engineering-report/SKILL.md",
        include_str!("../../builtin/reverse-engineering-report/SKILL.md"),
    ),
    (
        "runbook/SKILL.md",
        include_str!("../../builtin/runbook/SKILL.md"),
    ),
    (
        "rust-clippy-and-fmt/SKILL.md",
        include_str!("../../builtin/rust-clippy-and-fmt/SKILL.md"),
    ),
    (
        "spend-usage-audit/SKILL.md",
        include_str!("../../builtin/spend-usage-audit/SKILL.md"),
    ),
    (
        "test-plan/SKILL.md",
        include_str!("../../builtin/test-plan/SKILL.md"),
    ),
    (
        "token-frugal-working/SKILL.md",
        include_str!("../../builtin/token-frugal-working/SKILL.md"),
    ),
    (
        "ui-copy-review/SKILL.md",
        include_str!("../../builtin/ui-copy-review/SKILL.md"),
    ),
    (
        "vendor-comparison/SKILL.md",
        include_str!("../../builtin/vendor-comparison/SKILL.md"),
    ),
    (
        "weekly-report/SKILL.md",
        include_str!("../../builtin/weekly-report/SKILL.md"),
    ),
    (
        "working-in-americanai/SKILL.md",
        include_str!("../../builtin/working-in-americanai/SKILL.md"),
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
    /// Each default-on built-in skill ([`BUILTIN_DEFAULT_ON`]) gets a global "enabled" assignment the first time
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
        // Built-in content must scan clean. Say which finding stopped it, so a
        // build that ships a flagged skill fails with something actionable.
        let serious: Vec<String> = staged
            .scan
            .serious()
            .map(|f| {
                format!(
                    "{}:{} {:?} {:?}: {}",
                    f.file.as_deref().unwrap_or("-"),
                    f.line.map_or_else(|| "-".to_string(), |l| l.to_string()),
                    f.severity,
                    f.kind,
                    f.message
                )
            })
            .collect();
        if !serious.is_empty() {
            return Err(SkillError::ReviewRequired(format!(
                "built-in skills {BUILTIN_VERSION} were not installed: the scan reported {}",
                serious.join("; ")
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

    /// Give each default-on built-in skill a global assignment if it has none yet.
    async fn ensure_builtin_assignments(&self) -> SkillResult<()> {
        for info in self
            .store
            .skills_of_version(BUILTIN_PACKAGE_ID, BUILTIN_VERSION)
            .await?
            .into_iter()
            .filter(|i| BUILTIN_DEFAULT_ON.contains(&i.skill.name.as_str()))
        {
            self.store
                .insert_assignment_if_absent(&info.skill, &Scope::Global, true)
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "builtin_tests.rs"]
mod tests;
