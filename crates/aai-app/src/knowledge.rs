//! The Knowledge Base screen, and the passages handed to employees who have
//! no tools to look for themselves.
//!
//! People: whoever may view the company sees the documents that are for the
//! whole company. Adding, changing and deleting them, and seeing the ones
//! kept to a department or to named employees, needs `company.update`. Every
//! change is made by a signed-in person and put on the audit trail before it
//! is made; one that does not go through is recorded as failed.
//!
//! Employees: `aai_toolkit`'s `knowledge.*` tools, or, for those who have
//! none (they work through another company's app, or were hired without
//! tools), a few passages handed over with the work ([`handover`]). Both ask
//! [`KnowledgeBase`], which holds the one rule for who may read what.
//!
//! The text is stored in the database, so backups hold it.

pub(crate) mod handover;
pub(crate) mod in_records;

use crate::AppCore;
use crate::attachments::{AttachmentKind, MAX_TEXT_BYTES, Refusal, clean_name, recognise};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_memory::knowledge::{MAX_BODY_CHARS, MAX_TITLE_CHARS, Reader, Work};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, HumanActor, Resource};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use in_records::NOT_SHOWN;

pub use aai_memory::knowledge::{
    Audience, Document, DocumentDraft, DocumentId, DocumentInfo, KnowledgeBase, PassageHit,
    SaveOutcome, SaveRefusal, Shown, Source, SourceState, Sources,
};

/// Documents a search on the screen shows.
const SEARCH_LIMIT: usize = 20;
/// Longest search text used; the rest is ignored.
const MAX_QUERY_CHARS: usize = 500;

/// What the screen shows for a company.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnowledgeOverview {
    /// Last changed first.
    pub documents: Vec<DocumentInfo>,
    /// Whether the person may add, change and delete.
    pub can_edit: bool,
    pub max_title_chars: usize,
    pub max_body_chars: usize,
}

/// A save from the editor.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct KnowledgeSave {
    /// The document and the version that was edited; `None` adds one.
    #[serde(default)]
    pub replacing: Option<(DocumentId, u32)>,
    pub draft: DocumentDraft,
}

/// The text of a picked file, to look over before saving. Nothing is stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum OpenedFile {
    Text {
        file_name: String,
        title: String,
        body: String,
    },
    Refused {
        refusal: Refusal,
    },
}

impl AppCore {
    pub(crate) fn knowledge(&self) -> KnowledgeBase {
        KnowledgeBase::new(&self.db)
    }

    /// Authorise a read and say how much of the company's documents it covers.
    pub async fn knowledge_shown(&self, actor: &Actor, company: CompanyId) -> CoreResult<Shown> {
        let resource = Resource::Company(company);
        self.security
            .require(actor, Action::CompanyView, &resource)
            .await?;
        self.knowledge_in_records(actor, company).await
    }

    /// The signed-in person's name, for "saved by" on their documents.
    pub async fn knowledge_author(&self, actor: &Actor, human: &HumanActor) -> String {
        match self.security.get_user(actor, human.user_id()).await {
            Ok(user) => user.display_name,
            Err(e) => {
                tracing::warn!(error = %e, "could not read the signed-in user's name for a document");
                human.role().to_string()
            }
        }
    }

    pub async fn knowledge_overview(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<KnowledgeOverview> {
        let shown = self.knowledge_shown(actor, company).await?;
        Ok(KnowledgeOverview {
            documents: self.knowledge().list(company, shown).await?,
            can_edit: shown == Shown::All,
            max_title_chars: MAX_TITLE_CHARS,
            max_body_chars: MAX_BODY_CHARS,
        })
    }

    pub async fn knowledge_document(
        &self,
        actor: &Actor,
        company: CompanyId,
        id: DocumentId,
    ) -> CoreResult<Document> {
        let shown = self.knowledge_shown(actor, company).await?;
        self.knowledge()
            .get(company, id, shown)
            .await?
            .ok_or_else(|| CoreError::not_found("document", id))
    }

    /// The best passage of each document that matches.
    pub async fn knowledge_search(
        &self,
        actor: &Actor,
        company: CompanyId,
        query: &str,
    ) -> CoreResult<Vec<PassageHit>> {
        let shown = self.knowledge_shown(actor, company).await?;
        let query: String = query.chars().take(MAX_QUERY_CHARS).collect();
        Ok(self
            .knowledge()
            .search(company, &query, shown, SEARCH_LIMIT)
            .await?)
    }

    /// Add a document or save a changed one.
    pub async fn knowledge_save(
        &self,
        actor: &Actor,
        company: CompanyId,
        save: KnowledgeSave,
    ) -> CoreResult<SaveOutcome> {
        let Some(human) = actor.human() else {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can change the Knowledge Base".into(),
            ));
        };
        self.org.get_company(company).await?;
        let details = json!({
            "knowledge": if save.replacing.is_some() { "change" } else { "add" },
            "document": save.replacing.map(|(id, _)| id),
            "chars": save.draft.body.chars().count(),
            "readers": save.draft.audience,
        });
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                details.clone(),
            )
            .await?;
        let author = self.knowledge_author(actor, human).await;
        let outcome = self
            .knowledge()
            .save(company, save.replacing, save.draft, &author)
            .await
            .map_err(CoreError::from);
        let failure = match &outcome {
            Ok(SaveOutcome::Saved { .. }) => None,
            Ok(SaveOutcome::Refused { refusal }) => Some(format!("{refusal:?}")),
            Err(e) => Some(e.to_string()),
        };
        if let Some(reason) = failure {
            self.audit_knowledge_failure(actor, company, details, reason)
                .await;
        }
        outcome
    }

    /// Delete a document for good.
    pub async fn knowledge_delete(
        &self,
        actor: &Actor,
        company: CompanyId,
        id: DocumentId,
    ) -> CoreResult<()> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can change the Knowledge Base".into(),
            ));
        }
        let found = self.knowledge().get(company, id, Shown::All).await?;
        let details = json!({
            "knowledge": "delete",
            "document": id,
            "title": found.map(|d| d.info.title),
        });
        self.security
            .require_and_record(
                actor,
                Action::CompanyUpdate,
                &Resource::Company(company),
                details.clone(),
            )
            .await?;
        let outcome = match self.knowledge().delete(company, id).await {
            Ok(true) => return Ok(()),
            Ok(false) => CoreError::not_found("document", id),
            Err(e) => e.into(),
        };
        self.audit_knowledge_failure(actor, company, details, outcome.to_string())
            .await;
        Err(outcome)
    }

    async fn audit_knowledge_failure(
        &self,
        actor: &Actor,
        company: CompanyId,
        details: Value,
        reason: String,
    ) {
        let entry = AuditEntry::new(
            actor,
            Action::CompanyUpdate,
            &Resource::Company(company),
            AuditOutcome::Failed,
        )
        .with_reason(reason)
        .with_details(details);
        if let Err(e) = self.security.audit().record(entry).await {
            tracing::error!(error = %e, "could not record that a Knowledge Base change was not made");
        }
    }

    /// The text of a file the person picked (`data` is base64), recognised by
    /// its content like an attachment. Stores nothing.
    pub fn knowledge_open_file(
        &self,
        actor: &Actor,
        name: &str,
        data: &str,
    ) -> CoreResult<OpenedFile> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can open files".into(),
            ));
        }
        let too_large = Refusal::TooLarge {
            limit_bytes: MAX_TEXT_BYTES,
        };
        let refused = |refusal| Ok(OpenedFile::Refused { refusal });
        if data.len() > MAX_TEXT_BYTES.div_ceil(3) * 4 {
            return refused(too_large);
        }
        let bytes = BASE64
            .decode(data)
            .map_err(|e| CoreError::Invalid(format!("the file did not arrive intact: {e}")))?;
        match recognise(&bytes) {
            Ok((AttachmentKind::Text, _)) => {}
            Ok((AttachmentKind::Image | AttachmentKind::Voice, _)) => {
                return refused(Refusal::NotSupported);
            }
            Err(refusal) => return refused(refusal),
        }
        let body = String::from_utf8(bytes)
            .map_err(|e| CoreError::Internal(format!("recognised text is not UTF-8: {e}")))?;
        let file_name = clean_name(name);
        let title = file_name
            .rsplit_once('.')
            .map_or(file_name.as_str(), |(stem, _)| stem)
            .trim()
            .to_string();
        Ok(OpenedFile::Text {
            title: if title.is_empty() {
                file_name.clone()
            } else {
                title
            },
            file_name,
            body: body.trim_start_matches('\u{feff}').to_string(),
        })
    }

    /// What the Knowledge Base says about `about`, for an employee who works
    /// through a vendor's program and so has no tool to search it. Fenced,
    /// and empty when nothing fits.
    pub(crate) async fn knowledge_for_cli(
        &self,
        company: CompanyId,
        employee: EmployeeId,
        work: Option<&Work>,
        about: &str,
    ) -> String {
        handover::passages(&self.knowledge(), Reader { company, employee }, work, about).await
    }
}
