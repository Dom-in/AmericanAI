//! Progressive disclosure: catalogue → full instructions → bundled files.
//!
//! The three levels cost very different amounts of context, which is the
//! point: every agent carries the catalogue (a line per skill), loads a
//! skill's instructions only when a task calls for it, and reads a bundled
//! file only when the instructions send it there.

use super::{SkillService, blocking};
use crate::catalog::{Catalog, RankedSkill, build_catalog, estimate_tokens, rank_skills};
use crate::error::{SkillError, SkillResult};
use crate::inventory::{FileKind, SkillFile};
use crate::model::{
    AllowedTools, BundledFile, EffectiveSkill, LoadedSkill, ScopeSet, SkillInfo, SkillRef,
};
use crate::paths::{normalize_relative, read_within};
use crate::scan::tool_covered;
use crate::skill::{ParseMode, SKILL_FILE, files_of, parse_skill_md};
use crate::store::VersionRow;

impl SkillService {
    /// The compact skill listing for an employee's system prompt.
    ///
    /// Contains only skills that are approved, enabled and assigned to one of
    /// the employee's scopes. Order is deterministic (skill name, then
    /// package). The text never costs more than `token_budget` tokens as
    /// measured by [`estimate_tokens`]; see [`catalog_for_with`](Self::catalog_for_with)
    /// to budget with a real tokenizer.
    ///
    /// Served from what was recorded when the package was reviewed, not from
    /// disk, so editing installed files cannot change what appears here.
    pub async fn catalog_for(&self, scope: &ScopeSet, token_budget: usize) -> SkillResult<Catalog> {
        self.catalog_for_with(scope, token_budget, &estimate_tokens)
            .await
    }

    /// [`catalog_for`](Self::catalog_for) with the caller's own token counter.
    pub async fn catalog_for_with(
        &self,
        scope: &ScopeSet,
        token_budget: usize,
        count: &(dyn Fn(&str) -> usize + Sync),
    ) -> SkillResult<Catalog> {
        let skills: Vec<SkillInfo> = self
            .effective_skills(scope)
            .await?
            .into_iter()
            .map(|e| e.info)
            .collect();
        Ok(build_catalog(&skills, token_budget, count))
    }

    /// Shortlist the employee's skills that look relevant to a task
    /// description. Lexical matching only; see [`rank_skills`] for its limits.
    pub async fn rank(
        &self,
        scope: &ScopeSet,
        task: &str,
        limit: usize,
    ) -> SkillResult<Vec<RankedSkill>> {
        let skills: Vec<SkillInfo> = self
            .effective_skills(scope)
            .await?
            .into_iter()
            .map(|e| e.info)
            .collect();
        Ok(rank_skills(&skills, task, limit))
    }

    /// The installed, approved, intact version's record of a skill.
    async fn served(&self, skill: &SkillRef) -> SkillResult<(VersionRow, SkillInfo)> {
        self.require_not_archived(skill).await?;
        let (_, row) = self.verified_active(&skill.package_id).await?;
        let info = self
            .store
            .skills_of_version(&skill.package_id, &row.version.version)
            .await?
            .into_iter()
            .find(|s| s.skill.name == skill.name)
            .ok_or_else(|| SkillError::not_found("skill", skill))?;
        Ok((row, info))
    }

    /// Load a skill's full instructions.
    ///
    /// Before anything is returned the package's installed files are hashed
    /// and compared with what the user approved; on a mismatch the package is
    /// quarantined and this fails with [`SkillError::Quarantined`]. Pending,
    /// rejected, disabled and quarantined packages fail with
    /// [`SkillError::NotAvailable`] or `Quarantined`.
    ///
    /// When `caller` is given (an employee or run id; opaque), the usage
    /// counters for the skill are updated.
    ///
    /// This does not check assignment: use [`load_for`](Self::load_for) when
    /// the request comes from an agent.
    pub async fn load(&self, skill: &SkillRef, caller: Option<&str>) -> SkillResult<LoadedSkill> {
        let (row, info) = self.served(skill).await?;
        // Find the definition file as it is actually named (`SKILL.md`, or `skill.md` in tolerated folders).
        let prefix = format!("{}/", info.rel_dir);
        let definition = row
            .version
            .files
            .iter()
            .filter_map(|f| {
                f.path
                    .strip_prefix(&prefix)
                    .filter(|rest| !rest.contains('/'))
                    .map(|rest| (rest, f))
            })
            .filter(|(name, _)| name.eq_ignore_ascii_case(SKILL_FILE))
            .min_by_key(|(name, _)| *name != SKILL_FILE)
            .map(|(_, f)| f.path.clone())
            .ok_or_else(|| SkillError::not_found("file", format!("{prefix}{SKILL_FILE}")))?;
        let bytes = self.read_approved_file(&row, &definition).await?;
        let invalid = |message: String| SkillError::InvalidSkill {
            path: definition.clone(),
            diagnostics: vec![crate::skill::Diagnostic {
                level: crate::skill::DiagnosticLevel::Error,
                line: None,
                field: None,
                message,
            }],
        };
        let text =
            String::from_utf8(bytes).map_err(|_| invalid("SKILL.md is not valid UTF-8".into()))?;
        let parsed = parse_skill_md(&text, ParseMode::Compatible, None).map_err(|diagnostics| {
            SkillError::InvalidSkill {
                path: definition.clone(),
                diagnostics,
            }
        })?;
        let allowed = allowed_for(&info, row.version.granted.as_ref());
        let files = files_of(&row.version.files, &info.rel_dir);
        if let Some(caller) = caller.map(str::trim).filter(|c| !c.is_empty()) {
            self.store.record_usage(skill, caller).await?;
        }
        Ok(LoadedSkill {
            info,
            instructions: parsed.body,
            files,
            allowed,
        })
    }

    /// Resolve a skill by the name an agent used and load it, enforcing assignment.
    ///
    /// `name` is a catalogue display name: the bare skill name, or
    /// `package/name`. The skill must be effective for `scope`; anything else
    /// — unknown, unassigned, pending, disabled — is
    /// [`SkillError::NotAvailable`], deliberately without saying which.
    pub async fn load_for(
        &self,
        scope: &ScopeSet,
        name: &str,
        caller: Option<&str>,
    ) -> SkillResult<LoadedSkill> {
        let skill = self.resolve(scope, name).await?;
        self.load(&skill, caller).await
    }

    /// Find the effective skill an agent means by `name` (bare or `package/name`).
    pub async fn resolve(&self, scope: &ScopeSet, name: &str) -> SkillResult<SkillRef> {
        let name = name.trim();
        let effective = self.effective_skills(scope).await?;
        let matches: Vec<&EffectiveSkill> = effective
            .iter()
            .filter(|e| e.info.skill.name == name || e.info.skill.qualified() == name)
            .collect();
        match matches.as_slice() {
            [one] => Ok(one.info.skill.clone()),
            [] => Err(SkillError::NotAvailable(format!(
                "no skill named {name:?} is available here"
            ))),
            many => Err(SkillError::Invalid(format!(
                "{name:?} is ambiguous; use one of: {}",
                many.iter()
                    .map(|e| e.info.skill.qualified())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    /// The bundled files of an installed skill, relative to the skill directory.
    pub async fn list_files(&self, skill: &SkillRef) -> SkillResult<Vec<SkillFile>> {
        let (row, info) = self.served(skill).await?;
        Ok(files_of(&row.version.files, &info.rel_dir))
    }

    /// Read one bundled file of an installed skill.
    ///
    /// `relative_path` is relative to the skill directory. It is validated
    /// lexically (no absolute paths, drive letters, `..`, stream syntax,
    /// device names), must name a file that was part of the approved content,
    /// is opened without following links, must not exceed
    /// `Limits::max_read_bytes`, and the bytes returned must hash to the
    /// value recorded at approval. The package's integrity is verified first,
    /// as for [`load`](Self::load).
    pub async fn read_file(
        &self,
        skill: &SkillRef,
        relative_path: &str,
    ) -> SkillResult<BundledFile> {
        // Refuse bad paths before any lookup, so the answer does not depend on what is installed.
        let normal =
            normalize_relative(relative_path).map_err(|r| SkillError::path(relative_path, r))?;
        let (row, info) = self.served(skill).await?;
        let package_relative = format!("{}/{normal}", info.rel_dir);
        let Some(entry) = row
            .version
            .files
            .iter()
            .find(|f| f.path == package_relative)
            .cloned()
        else {
            return Err(SkillError::not_found("file", format!("{skill}:{normal}")));
        };
        // Resolve inside the skill's own directory, not the package root: the root of trust for this call.
        let skill_root = self.abs(&row.install_dir).join(&info.rel_dir);
        let max = self.limits.max_read_bytes;
        let rel = normal.clone();
        let bytes = blocking(move || read_within(&skill_root, &rel, max)).await?;
        let sha256 = crate::inventory::sha256_hex(&bytes);
        if sha256 != entry.sha256 {
            let reason = format!("{package_relative} changed between verification and reading");
            self.quarantine(&skill.package_id, &row.version.version, &reason)
                .await?;
            return Err(SkillError::Quarantined {
                package: skill.package_id.clone(),
                version: row.version.version.clone(),
                reason,
            });
        }
        Ok(BundledFile {
            kind: FileKind::of(&normal),
            path: normal,
            bytes,
            sha256,
        })
    }

    /// The network hosts the owner currently grants `package_id`: those of
    /// its active version when it is installed, enabled and approved, and
    /// none otherwise (also when it is not installed at all). Used to narrow
    /// a run's recorded network limit after a restart; it never widens one.
    pub async fn granted_network_hosts(&self, package_id: &str) -> SkillResult<Vec<String>> {
        match self.store.package(package_id).await? {
            Some(package) if package.enabled => Ok(self
                .granted_permissions(package_id)
                .await?
                .network_hosts
                .into_iter()
                .collect()),
            _ => Ok(Vec::new()),
        }
    }

    /// What this skill may ask the tool layer for.
    ///
    /// The result is the skill's own `allowed-tools` request intersected with
    /// the permissions the user granted its package: the grant is a ceiling,
    /// and a skill or package can never raise it. Returns nothing for
    /// packages that are not installed, enabled and approved.
    ///
    /// This crate only reports. The tool layer must enforce the answer
    /// outside the model, and may apply stricter policy of its own.
    pub async fn allowed_tools_for(&self, skill: &SkillRef) -> SkillResult<AllowedTools> {
        let package = self.package_row(&skill.package_id).await?;
        let Some(active) = package.active_version.filter(|_| package.enabled) else {
            return Ok(AllowedTools::default());
        };
        let row = self.version_row(&skill.package_id, &active).await?;
        if row.version.state != crate::model::VersionState::Approved {
            return Ok(AllowedTools::default());
        }
        let info = self
            .store
            .skills_of_version(&skill.package_id, &active)
            .await?
            .into_iter()
            .find(|s| s.skill.name == skill.name)
            .ok_or_else(|| SkillError::not_found("skill", skill))?;
        Ok(allowed_for(&info, row.version.granted.as_ref()))
    }
}

/// Intersect a skill's request with its package's grant.
fn allowed_for(info: &SkillInfo, granted: Option<&crate::manifest::Permissions>) -> AllowedTools {
    let Some(granted) = granted else {
        return AllowedTools {
            denied: info.allowed_tools.clone(),
            ..AllowedTools::default()
        };
    };
    let (tools, denied): (Vec<String>, Vec<String>) = info
        .allowed_tools
        .iter()
        .cloned()
        .partition(|t| tool_covered(t, &granted.tools));
    AllowedTools {
        tools,
        denied,
        network_hosts: granted.network_hosts.iter().cloned().collect(),
        filesystem: granted.filesystem.iter().cloned().collect(),
        scripts: granted.scripts,
    }
}
