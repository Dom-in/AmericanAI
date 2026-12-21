//! The company handbook: standing instructions the owner writes for every
//! employee of a company (see `aai_workforce::HandbookPreparer`, which puts
//! the current version into every run).
//!
//! Reading is open to whoever may view the company (`company.view`). Saving a version is an
//! owner decision (`company.handbook_edit`), made by a signed-in person and
//! put on the audit trail before the version is stored; a save that does
//! not go through is recorded as failed. Versions are never changed or
//! removed: restoring an old one saves it again as the newest.
//!
//! The handbook grants nothing. It is text in the prompt; tool grants,
//! approvals, budgets and policy are read from their own stores.

use crate::AppCore;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
pub use aai_workforce::{HANDBOOK_MAX_CHARS, HANDBOOK_NOTE_MAX_CHARS, HandbookVersion};
use aai_workforce::{HandbookEdit, HandbookStore};
use serde::Serialize;
use serde_json::json;

/// What the Handbook section shows: every version, newest first, and the limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CompanyHandbook {
    pub company_id: CompanyId,
    /// Newest first. The first entry is what employees get now (nothing when
    /// it is empty or there is none).
    pub versions: Vec<HandbookVersion>,
    pub max_chars: usize,
    pub note_max_chars: usize,
}

/// A save from the Handbook section.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct HandbookSave {
    pub body: String,
    #[serde(default)]
    pub note: Option<String>,
    /// The version the owner was editing; `None` when there was none.
    pub base_version: Option<u32>,
}

impl AppCore {
    fn handbook_store(&self) -> HandbookStore {
        HandbookStore::new(self.db.pool().clone())
    }

    /// The company's handbook with its whole history.
    pub async fn company_handbook(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<CompanyHandbook> {
        self.org.get_company(company).await?;
        self.security
            .require(actor, Action::CompanyView, &Resource::Company(company))
            .await?;
        Ok(CompanyHandbook {
            company_id: company,
            versions: self.handbook_store().history(company).await?,
            max_chars: HANDBOOK_MAX_CHARS,
            note_max_chars: HANDBOOK_NOTE_MAX_CHARS,
        })
    }

    /// Save a new version of the company's handbook. Owners only, signed in
    /// at the desk; audited. Refused when someone saved a version since
    /// `base_version`, when it is too long, or when nothing changed.
    pub async fn company_handbook_save(
        &self,
        actor: &Actor,
        company: CompanyId,
        save: HandbookSave,
    ) -> CoreResult<HandbookVersion> {
        let Some(human) = actor.human() else {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can change a company's handbook".into(),
            ));
        };
        self.org.get_company(company).await?;
        let resource = Resource::Company(company);
        let chars = save.body.chars().count();
        self.security
            .require_and_record(
                actor,
                Action::CompanyHandbookEdit,
                &resource,
                json!({
                    "handbook": "save",
                    "base_version": save.base_version,
                    "version": save.base_version.unwrap_or(0) + 1,
                    "chars": chars,
                    "note": save.note,
                }),
            )
            .await?;
        let author = match self.security.get_user(actor, human.user_id()).await {
            Ok(user) => user.display_name,
            Err(e) => {
                tracing::warn!(error = %e, "could not read the signed-in user's name for the handbook history");
                human.role().to_string()
            }
        };
        let saved = self
            .handbook_store()
            .save(
                company,
                HandbookEdit {
                    body: save.body,
                    note: save.note,
                    author,
                    base_version: save.base_version,
                },
            )
            .await;
        if let Err(e) = &saved {
            let entry = AuditEntry::new(
                actor,
                Action::CompanyHandbookEdit,
                &resource,
                AuditOutcome::Failed,
            )
            .with_reason(e.to_string())
            .with_details(json!({ "handbook": "save", "base_version": save.base_version }));
            if let Err(audit) = self.security.audit().record(entry).await {
                tracing::error!(error = %audit, "could not record that a handbook save was not applied");
            }
        }
        saved
    }
}
