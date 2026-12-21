//! Skill proposals on the service: propose, edit, approve, reject.
//!
//! Who may do what (checked here, on top of whatever the application's
//! authorisation layer decides first):
//!
//! - **propose** from reviewed work: a signed-in person, the system, or an
//!   AI employee other than the one whose work it was (a reviewing manager);
//! - **save a run as a skill**: a signed-in person;
//! - **edit, approve, reject**: a signed-in owner or admin whose company
//!   scope covers the proposal's company. Nothing else can make a proposal
//!   active.

use super::{SkillService, actor_label};
use crate::error::{SkillError, SkillResult};
use crate::proposal::draft::{self, check_text};
use crate::proposal::store;
use crate::proposal::{
    ProposalOrigin, ProposalSource, ProposalState, ProposeResult, SkillProposal,
};
use crate::skill::ParsedSkill;
use aai_security::{Actor, CompanyScope, Role};
use serde_json::json;
use sqlx::SqliteConnection;

fn refuse(message: String) -> SkillError {
    SkillError::NotPermitted(message)
}

fn check_id(field: &str, value: &str) -> SkillResult<()> {
    if value.trim().is_empty() || value.len() > 200 || value.chars().any(char::is_control) {
        return Err(SkillError::Invalid(format!(
            "{field} must be 1-200 characters without control characters"
        )));
    }
    Ok(())
}

/// A signed-in owner or admin whose scope covers `company`.
pub(super) fn require_approver(actor: &Actor, company: &str) -> SkillResult<String> {
    let Some(human) = actor.human() else {
        return Err(refuse(format!(
            "only a person signed in as owner or admin decides on skill proposals, not {}",
            actor_label(actor)
        )));
    };
    if !matches!(human.role(), Role::Owner | Role::Admin) {
        return Err(refuse(format!(
            "a {} may not decide on skill proposals; an owner or admin decides",
            human.role().as_str()
        )));
    }
    if let CompanyScope::Only(allowed) = human.scope() {
        let inside = company
            .parse::<aai_core::id::CompanyId>()
            .is_ok_and(|c| allowed.contains(&c));
        if !inside {
            return Err(refuse(
                "this belongs to a company outside this user's scope".to_string(),
            ));
        }
    }
    Ok(actor_label(actor))
}

pub(super) fn not_found(id: &str) -> SkillError {
    SkillError::not_found("skill proposal", id)
}

impl SkillService {
    /// Draft a skill from reviewed work and store it as a proposal awaiting the owner.
    ///
    /// Idempotent per `(task_id, source_ref)`: proposing the same review again
    /// returns the existing proposal (whatever its state) with `created == false`.
    pub async fn propose_from_task(
        &self,
        by: &Actor,
        source: ProposalSource,
    ) -> SkillResult<ProposeResult> {
        self.propose(by, source, ProposalOrigin::ReviewedTask).await
    }

    /// Draft a skill from work the company has finished several times. The
    /// same path; the draft waits for the owner.
    pub async fn propose_from_repeated_work(
        &self,
        by: &Actor,
        source: ProposalSource,
    ) -> SkillResult<ProposeResult> {
        self.propose(by, source, ProposalOrigin::RepeatedWork).await
    }

    /// "Save this run as a skill": the same path, started by a person.
    pub async fn save_run_as_skill(
        &self,
        by: &Actor,
        source: ProposalSource,
    ) -> SkillResult<ProposeResult> {
        if !by.is_human() {
            return Err(refuse(format!(
                "saving a run as a skill is done by a signed-in person, not {}",
                actor_label(by)
            )));
        }
        self.propose(by, source, ProposalOrigin::SavedRun).await
    }

    async fn propose(
        &self,
        by: &Actor,
        source: ProposalSource,
        origin: ProposalOrigin,
    ) -> SkillResult<ProposeResult> {
        match by {
            Actor::Device(_) => {
                return Err(refuse("a paired device cannot propose skills".into()));
            }
            Actor::Employee(e) if e.to_string() == source.employee_id.trim() => {
                return Err(refuse(
                    "an employee cannot turn its own work into a skill; the reviewer or the owner does".into(),
                ));
            }
            _ => {}
        }
        for (field, value) in [
            ("company_id", &source.company_id),
            ("employee_id", &source.employee_id),
            ("task_id", &source.task_id),
            ("source_ref", &source.source_ref),
        ] {
            check_id(field, value)?;
        }
        source
            .permissions
            .validate()
            .map_err(|m| SkillError::Invalid(format!("source permissions: {m}")))?;
        let name = draft::name_for(&source);
        let (text, findings) =
            draft::draft(&source, origin, &name, self.limits.max_skill_md_bytes)?;
        let now = aai_core::now();
        let proposal = SkillProposal {
            id: uuid::Uuid::now_v7().to_string(),
            origin,
            state: ProposalState::Pending,
            revision: 1,
            company_id: source.company_id.trim().to_string(),
            employee_id: source.employee_id.trim().to_string(),
            task_id: source.task_id.trim().to_string(),
            source_ref: source.source_ref.trim().to_string(),
            skill_name: name,
            skill_md: text,
            ceiling: source.permissions.clone(),
            findings,
            proposed_by: actor_label(by),
            edited_by: None,
            decided_by: None,
            decided_at: None,
            decision_note: None,
            package_id: None,
            version: None,
            last_error: None,
            created_at: now,
            updated_at: now,
        };
        let mut tx = store::begin(self.db.pool()).await?;
        if let Some(existing) =
            store::by_source(&mut tx, &proposal.task_id, &proposal.source_ref).await?
        {
            tx.commit().await?;
            return Ok(ProposeResult {
                proposal: existing,
                created: false,
            });
        }
        store::insert(&mut tx, &proposal).await?;
        tx.commit().await?;
        self.record(
            "skill_proposed",
            None,
            None,
            format!(
                "Skill {:?} proposed from task {} by {}",
                proposal.skill_name, proposal.task_id, proposal.proposed_by
            ),
            json!({
                "proposal_id": proposal.id, "origin": origin, "task_id": proposal.task_id,
                "employee_id": proposal.employee_id, "company_id": proposal.company_id,
                "serious_findings": proposal.serious_findings(),
            }),
        )
        .await?;
        Ok(ProposeResult {
            proposal,
            created: true,
        })
    }

    /// Proposals, newest first, optionally in one state.
    pub async fn skill_proposals(
        &self,
        state: Option<ProposalState>,
    ) -> SkillResult<Vec<SkillProposal>> {
        Ok(store::list(self.db.pool(), state).await?)
    }

    pub async fn skill_proposal(&self, id: &str) -> SkillResult<SkillProposal> {
        store::by_id(self.db.pool(), id)
            .await?
            .ok_or_else(|| not_found(id))
    }

    /// Replace the text of a pending proposal. `revision` is the one the editor saw.
    pub async fn edit_skill_proposal(
        &self,
        by: &Actor,
        id: &str,
        revision: i64,
        skill_md: &str,
    ) -> SkillResult<SkillProposal> {
        let current = self.skill_proposal(id).await?;
        let label = require_approver(by, &current.company_id)?;
        let mut tx = store::begin(self.db.pool()).await?;
        match self
            .write_edit(&mut tx, id, revision, skill_md, &label)
            .await
        {
            Ok(_) => tx.commit().await?,
            Err(e) => {
                tx.rollback().await?;
                return Err(e);
            }
        }
        self.record(
            "skill_proposal_edited",
            None,
            None,
            format!("Skill proposal {id} edited by {label}"),
            json!({ "proposal_id": id, "by": label }),
        )
        .await?;
        self.skill_proposal(id).await
    }

    pub(super) async fn write_edit(
        &self,
        conn: &mut SqliteConnection,
        id: &str,
        revision: i64,
        text: &str,
        by: &str,
    ) -> SkillResult<(SkillProposal, ParsedSkill)> {
        let p = store::get(conn, id).await?.ok_or_else(|| not_found(id))?;
        if p.state != ProposalState::Pending {
            return Err(SkillError::Conflict(format!(
                "the proposal is {}, not pending",
                p.state.as_str()
            )));
        }
        if p.revision != revision {
            return Err(SkillError::Conflict(format!(
                "the proposal changed since it was opened (revision {revision}, now {}); review it again",
                p.revision
            )));
        }
        let (parsed, findings) = check_text(text, &p.ceiling, self.limits.max_skill_md_bytes)?;
        if text != p.skill_md
            && !store::set_text(conn, id, text, &parsed.meta.name, &findings, by).await?
        {
            return Err(SkillError::Conflict(
                "the proposal changed while it was being edited".into(),
            ));
        }
        let updated = store::get(conn, id).await?.ok_or_else(|| not_found(id))?;
        Ok((updated, parsed))
    }
}
