//! Approving and rejecting skill proposals.
//!
//! Approval runs in three steps so that no write transaction is held while
//! the install pipeline uses the database:
//!
//! 1. **claim** (one `BEGIN IMMEDIATE` transaction): the proposal must be
//!    pending at the revision the owner saw; the final text (the owner's edit,
//!    if any) is checked against the permission ceiling and the scan; the
//!    target skill must not be locked; the proposal becomes `approving`;
//! 2. **install**: the text is written as a package (`local.learned.<name>`,
//!    next minor version), staged through the normal pipeline and approved
//!    with exactly the permissions it requests, which never exceed the ceiling;
//! 3. **finish**: the proposal becomes `approved` and the skill is assigned.
//!
//! If step 2 fails, the staged version (if any) is rejected, the proposal
//! goes back to `pending` with the error recorded, and the error is returned.

use super::assign::validate_scope;
use super::install::StageOptions;
use super::proposals::{not_found, require_approver};
use super::{SkillService, blocking};
use crate::error::{SkillError, SkillResult};
use crate::fetch::Fetched;
use crate::manifest::{Contents, MANIFEST_FILE, MANIFEST_FORMAT, PackageManifest, Permissions};
use crate::model::{Approval, PackageVersion, Scope, SkillRef};
use crate::proposal::draft::{package_id_for, serious};
use crate::proposal::store;
use crate::proposal::{ProposalApproval, ProposalInstalled, ProposalState, SkillProposal};
use crate::scan::tool_covered;
use crate::skill::{ParsedSkill, SKILL_FILE};
use aai_security::Actor;
use semver::Version;
use serde_json::json;
use sqlx::SqliteConnection;

/// What application restarts write into proposals that were half-way through approval.
pub const INTERRUPTED_APPROVAL: &str = "the application stopped while this proposal was being approved; \
check the Skills screen for a learned package from it before approving again";

fn clip(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

impl SkillService {
    /// Approve a proposal: install its (possibly edited) text as a skill and
    /// assign it to `approval.scopes` (the source company when empty).
    pub async fn approve_skill_proposal(
        &self,
        by: &Actor,
        id: &str,
        approval: ProposalApproval,
    ) -> SkillResult<ProposalInstalled> {
        let current = self.skill_proposal(id).await?;
        let label = require_approver(by, &current.company_id)?;
        for scope in &approval.scopes {
            validate_scope(scope)?;
        }
        let mut tx = store::begin(self.db.pool()).await?;
        let (proposal, parsed) = match self.claim(&mut tx, id, &approval, &label).await {
            Ok(claimed) => {
                tx.commit().await?;
                claimed
            }
            Err(e) => {
                tx.rollback().await?;
                return Err(e);
            }
        };
        let version = match self
            .install_proposal(&proposal, &parsed, &label, approval.acknowledge_findings)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                let message = e.to_string();
                store::release(self.db.pool(), id, &message).await?;
                self.record(
                    "skill_proposal_failed",
                    None,
                    None,
                    format!("Approving skill proposal {id} failed: {message}"),
                    json!({ "proposal_id": id, "by": label, "error": message }),
                )
                .await?;
                return Err(e);
            }
        };
        let package_id = version.package_id.clone();
        if !store::finish(self.db.pool(), id, &package_id, &version.version, &label).await? {
            return Err(SkillError::Conflict(format!(
                "proposal {id} left the approving state while {package_id} {} was installed",
                version.version
            )));
        }
        let scopes = if approval.scopes.is_empty() {
            vec![Scope::Company(proposal.company_id.clone())]
        } else {
            approval.scopes.clone()
        };
        let skill = SkillRef::new(package_id.clone(), parsed.meta.name.clone());
        for scope in &scopes {
            if let Err(e) = self.assign(&skill, scope, true).await {
                let message = format!("installed, but assigning it failed: {e}");
                store::note_error(self.db.pool(), id, &message).await?;
                return Err(e);
            }
        }
        self.record(
            "skill_proposal_approved",
            Some(&package_id),
            Some(&version.version),
            format!("Skill proposal {id} approved by {label} as {skill}"),
            json!({
                "proposal_id": id, "by": label, "task_id": proposal.task_id,
                "granted": version.granted, "scopes": scopes,
            }),
        )
        .await?;
        Ok(ProposalInstalled {
            proposal: self.skill_proposal(id).await?,
            version,
            scopes,
        })
    }

    /// Step 1, inside the caller's write transaction.
    async fn claim(
        &self,
        conn: &mut SqliteConnection,
        id: &str,
        approval: &ProposalApproval,
        by: &str,
    ) -> SkillResult<(SkillProposal, ParsedSkill)> {
        let stored = store::get(conn, id).await?.ok_or_else(|| not_found(id))?;
        let text = approval.skill_md.as_deref().unwrap_or(&stored.skill_md);
        let (proposal, parsed) = self
            .write_edit(conn, id, approval.revision, text, by)
            .await?;
        let serious = serious(&proposal.findings);
        if serious > 0 && !approval.acknowledge_findings {
            return Err(SkillError::ReviewRequired(format!(
                "the scan reported {serious} finding(s) of high or critical severity in the proposal; they must be acknowledged explicitly"
            )));
        }
        let package_id = package_id_for(&parsed.meta.name);
        if store::is_locked(conn, &package_id, &parsed.meta.name).await? {
            return Err(SkillError::Conflict(format!(
                "{package_id}/{} is locked; unlock it before replacing it",
                parsed.meta.name
            )));
        }
        if !store::claim(conn, id).await? {
            return Err(SkillError::Conflict(format!(
                "proposal {id} is no longer pending"
            )));
        }
        let mut proposal = proposal;
        proposal.state = ProposalState::Approving;
        Ok((proposal, parsed))
    }

    async fn next_learned_version(&self, package_id: &str) -> SkillResult<String> {
        let newest = self
            .store
            .versions(package_id)
            .await?
            .iter()
            .filter_map(|v| Version::parse(&v.version.version).ok())
            .max();
        Ok(match newest {
            Some(v) => Version::new(v.major, v.minor + 1, 0),
            None => Version::new(1, 0, 0),
        }
        .to_string())
    }

    /// Step 2: write, stage and approve the package.
    async fn install_proposal(
        &self,
        proposal: &SkillProposal,
        parsed: &ParsedSkill,
        by: &str,
        acknowledge_findings: bool,
    ) -> SkillResult<PackageVersion> {
        let name = parsed.meta.name.clone();
        let package_id = package_id_for(&name);
        let version = self.next_learned_version(&package_id).await?;
        let requested = Permissions {
            tools: parsed.meta.allowed_tools.iter().cloned().collect(),
            ..Permissions::none()
        };
        let manifest = PackageManifest {
            format: MANIFEST_FORMAT,
            id: package_id.clone(),
            name: clip(&format!("Learned: {name}"), 100),
            version: version.clone(),
            publisher: crate::proposal::LEARNED_PUBLISHER.into(),
            license: "Proprietary".into(),
            description: clip(&parsed.meta.description, 2000),
            homepage: None,
            contents: Contents {
                skills: vec![name.clone()],
                ..Contents::default()
            },
            permissions: requested,
        };
        let manifest_text = toml::to_string(&manifest).map_err(|e| {
            SkillError::Invalid(format!("could not write the package manifest: {e}"))
        })?;
        let scratch = self.new_scratch()?;
        let root = scratch.join("proposal");
        let (dir, text, skill_name) = (root.clone(), proposal.skill_md.clone(), name.clone());
        let written = blocking(move || {
            let skill_dir = dir.join(&skill_name);
            std::fs::create_dir_all(&skill_dir)
                .map_err(|e| SkillError::io("creating the proposal package", e))?;
            std::fs::write(dir.join(MANIFEST_FILE), manifest_text)
                .map_err(|e| SkillError::io("writing the proposal manifest", e))?;
            std::fs::write(skill_dir.join(SKILL_FILE), text)
                .map_err(|e| SkillError::io("writing the proposal SKILL.md", e))
        })
        .await;
        let staged = match written {
            Ok(()) => {
                let opts = StageOptions {
                    origin: format!("skill proposal {} (task {})", proposal.id, proposal.task_id),
                    ..StageOptions::default()
                };
                self.stage_fetched(Fetched::Folder(root), opts).await
            }
            Err(e) => Err(e),
        };
        self.discard_scratch(&scratch);
        let staged = staged?;
        let checked = if staged.package_id != package_id || staged.version != version {
            Err(SkillError::Conflict(format!(
                "staging produced {} {} instead of {package_id} {version}",
                staged.package_id, staged.version
            )))
        } else if !within_ceiling(&staged.requested, &proposal.ceiling) {
            Err(SkillError::ExceedsSource(staged.requested.describe()))
        } else {
            self.approve(
                &package_id,
                &version,
                Approval {
                    content_hash: staged.content_hash.clone(),
                    granted: staged.requested.clone(),
                    approved_by: by.to_string(),
                    acknowledge_findings,
                },
            )
            .await
        };
        match checked {
            Ok(v) => Ok(v),
            Err(e) => match self
                .reject(
                    &staged.package_id,
                    &staged.version,
                    &format!("proposal approval failed: {e}"),
                )
                .await
            {
                Ok(_) => Err(e),
                Err(r) => Err(SkillError::Conflict(format!(
                    "{e}; the staged version could not be withdrawn either: {r}"
                ))),
            },
        }
    }

    /// Decline a pending proposal. Nothing is installed; the record is kept.
    pub async fn reject_skill_proposal(
        &self,
        by: &Actor,
        id: &str,
        reason: &str,
    ) -> SkillResult<SkillProposal> {
        let current = self.skill_proposal(id).await?;
        let label = require_approver(by, &current.company_id)?;
        let reason = match reason.trim() {
            "" => "no reason given".to_string(),
            r => clip(r, 2000),
        };
        let mut tx = store::begin(self.db.pool()).await?;
        let state = store::get(&mut tx, id).await?.map(|p| p.state);
        if state != Some(ProposalState::Pending)
            || !store::reject(&mut tx, id, &label, &reason).await?
        {
            tx.rollback().await?;
            return Err(match state {
                None => not_found(id),
                Some(s) => {
                    SkillError::Conflict(format!("the proposal is {}, not pending", s.as_str()))
                }
            });
        }
        tx.commit().await?;
        self.record(
            "skill_proposal_rejected",
            None,
            None,
            format!("Skill proposal {id} rejected by {label}: {reason}"),
            json!({ "proposal_id": id, "by": label, "reason": reason }),
        )
        .await?;
        self.skill_proposal(id).await
    }

    /// Return proposals stuck in `approving` (the process stopped during an
    /// approval) to `pending`, with a note. Call once at startup. Returns how many.
    pub async fn release_interrupted_proposals(&self) -> SkillResult<u64> {
        Ok(store::release_all(self.db.pool(), INTERRUPTED_APPROVAL).await?)
    }
}

/// Only tools, each covered by the ceiling; no network, filesystem or scripts.
fn within_ceiling(requested: &Permissions, ceiling: &Permissions) -> bool {
    requested.network_hosts.is_empty()
        && requested.filesystem.is_empty()
        && !requested.scripts
        && requested
            .tools
            .iter()
            .all(|t| tool_covered(t, &ceiling.tools))
}
