//! The Knowledge Base part of an import: every document passes the policy one
//! added by hand passes, and gets the readers of the file or fewer.

use super::item;
use crate::error::{BundleError, BundleResult};
use crate::model::{DocumentDef, ReadersDef};
use crate::plan::{ImportPlan, ItemKind, PlanItem, PlannedAction};
use crate::services::BundleServices;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_memory::knowledge::{
    Audience, DocumentDraft, DocumentId, KnowledgeBase, SaveOutcome, SaveRefusal,
};
use aai_security::HumanActor;
use std::collections::HashMap;

fn draft(d: &DocumentDef, audience: Audience) -> DocumentDraft {
    DocumentDraft {
        title: d.title.clone(),
        body: d.body.clone(),
        file_name: d.file_name.clone(),
        audience,
    }
}

fn why(refusal: &SaveRefusal) -> String {
    match refusal {
        SaveRefusal::NoTitle => "it has no name".into(),
        SaveRefusal::TitleTooLong { limit_chars } => {
            format!("its name is longer than {limit_chars} characters")
        }
        SaveRefusal::NoText => "it has no text".into(),
        SaveRefusal::TooLong { chars, limit_chars } => {
            format!("it has {chars} characters; the limit is {limit_chars}")
        }
        SaveRefusal::HoldsSecret { what } => {
            format!("it seems to contain a password or an access key ({what})")
        }
        SaveRefusal::TooMany { limit } => format!("a company can have {limit} documents"),
        SaveRefusal::NoReaders | SaveRefusal::ReaderNotFound | SaveRefusal::ChangedMeanwhile => {
            "its readers were not found".into()
        }
    }
}

/// A title for the review screen. The file is untrusted, and one refused for
/// its long name is shown too.
fn shown_title(title: &str, max_chars: usize) -> String {
    let mut line = title.split_whitespace().collect::<Vec<_>>().join(" ");
    line.retain(|c| !c.is_control());
    match line.char_indices().nth(max_chars) {
        None => line,
        Some(_) => {
            let kept: String = line.chars().take(max_chars.saturating_sub(1)).collect();
            format!("{kept}…")
        }
    }
}

impl BundleServices {
    pub(super) fn preview_documents(
        &self,
        documents: &[DocumentDef],
        items: &mut Vec<PlanItem>,
        warnings: &mut Vec<String>,
    ) {
        let mut coming = 0;
        for d in documents {
            let title = shown_title(&d.title, self.limits.max_short_chars);
            let action = if self.knowledge.is_none() {
                PlannedAction::Skip("the Knowledge Base is not available".into())
            } else {
                match KnowledgeBase::judge_import(draft(d, Audience::Company)) {
                    Ok(hidden) => {
                        coming += 1;
                        if hidden > 0 {
                            warnings.push(format!(
                                "Document \"{title}\": {hidden} value(s) that look like a password \
                                 will be stored as [redacted]."
                            ));
                        }
                        if d.readers == ReadersDef::Employees(Vec::new()) {
                            warnings.push(format!(
                                "Document \"{title}\": nobody can read it until you choose readers."
                            ));
                        }
                        PlannedAction::Create
                    }
                    Err(refusal) => PlannedAction::Skip(why(&refusal)),
                }
            };
            items.push(item(&d.key, ItemKind::Document, &title, action));
        }
        if coming > 0 {
            warnings.push(format!(
                "The file brings {coming} document(s) for the Knowledge Base. Employees look \
                 things up in them and rely on what they say. Leave out the ones you do not trust."
            ));
        }
    }

    pub(super) async fn write_documents(
        &self,
        plan: &ImportPlan,
        actor: &HumanActor,
        company: CompanyId,
        departments: &HashMap<String, DepartmentId>,
        employees: &HashMap<String, EmployeeId>,
    ) -> BundleResult<HashMap<String, DocumentId>> {
        let mut out = HashMap::new();
        let Some(knowledge) = &self.knowledge else {
            return Ok(out);
        };
        let author = match &plan.author {
            Some(name) => name.clone(),
            None => actor.role().to_string(),
        };
        // The file lists the last saved one first; saving in the other
        // direction keeps that order.
        for d in plan.bundle.payload.documents.iter().rev() {
            if plan.is_excluded(&d.key) || super::apply::skipped(plan, &d.key) {
                continue;
            }
            let unknown = |k: &str| BundleError::rejected(format!("unknown reference {k:?}"));
            let audience = match &d.readers {
                ReadersDef::Company => Audience::Company,
                ReadersDef::Department(k) => Audience::Department {
                    department: Some(*departments.get(k).ok_or_else(|| unknown(k))?),
                },
                ReadersDef::Employees(keys) => Audience::Employees {
                    employees: keys
                        .iter()
                        .map(|k| employees.get(k).copied().ok_or_else(|| unknown(k)))
                        .collect::<BundleResult<_>>()?,
                },
            };
            match knowledge
                .import(company, draft(d, audience), &author)
                .await?
            {
                SaveOutcome::Saved { document, .. } => {
                    out.insert(d.key.clone(), document.id);
                }
                SaveOutcome::Refused { refusal } => {
                    return Err(BundleError::NotApplicable(format!(
                        "document \"{}\": {}",
                        shown_title(&d.title, self.limits.max_short_chars),
                        why(&refusal)
                    )));
                }
            }
        }
        Ok(out)
    }
}
