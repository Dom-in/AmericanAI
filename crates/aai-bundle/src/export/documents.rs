//! The Knowledge Base part of an export.

use super::Ctx;
use crate::error::BundleResult;
use crate::model::{DocumentDef, ReadersDef};
use crate::scrub::strip_secrets;
use crate::services::BundleServices;
use aai_core::id::CompanyId;
use aai_memory::knowledge::{Audience, DocumentDraft, KnowledgeBase, Shown};
use serde::Serialize;

/// What became of the company's documents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ExportedDocuments {
    pub included: usize,
    /// Names of those that did not fit or could not be imported again.
    pub left_out: Vec<String>,
    /// How many are left out because the person may not open them.
    pub not_shown: usize,
}

impl BundleServices {
    /// Documents travel as written, local paths included: they are the
    /// content itself, and an owner who deletes the company wants them back.
    /// Only credentials are taken out, by the policy they were added under.
    pub(super) async fn export_documents(
        &self,
        ctx: &mut Ctx,
        company: CompanyId,
        shown: Shown,
    ) -> BundleResult<(Vec<DocumentDef>, ExportedDocuments)> {
        let mut out = Vec::new();
        let mut report = ExportedDocuments::default();
        let Some(knowledge) = &self.knowledge else {
            ctx.notes
                .push("Knowledge Base documents were not exported".into());
            return Ok((out, report));
        };
        let listed = knowledge.list(company, shown).await?;
        let all = knowledge.list(company, Shown::All).await?.len();
        report.not_shown = all.saturating_sub(listed.len());
        if report.not_shown > 0 {
            ctx.notes.push(format!(
                "{} Knowledge Base document(s) you may not open were left out",
                report.not_shown
            ));
        }
        let mut bytes = 0;
        for info in listed {
            // Deleted since the list was read: gone here too.
            let Some(document) = knowledge.get(company, info.id, shown).await? else {
                continue;
            };
            let key = format!("k{}", out.len() + 1);
            let (title, in_title) = strip_secrets(&document.info.title);
            let (body, in_body) = strip_secrets(&document.body);
            let (file_name, in_name) = match &document.info.file_name {
                Some(name) => {
                    let (name, found) = strip_secrets(name);
                    (Some(name), found)
                }
                None => (None, 0),
            };
            let draft = DocumentDraft {
                title: title.clone(),
                body: body.clone(),
                file_name: file_name.clone(),
                audience: Audience::Company,
            };
            if KnowledgeBase::judge_import(draft).is_err() {
                ctx.notes.push(format!(
                    "document \"{title}\": left out, because it could not be imported again"
                ));
                report.left_out.push(title);
                continue;
            }
            let readers = readers(ctx, &title, &document.info.audience);
            let def = DocumentDef {
                key,
                title,
                body,
                file_name,
                readers,
            };
            // As it is written to the file: a line break takes two bytes there.
            let size = serde_json::to_string(&def)?.len();
            if bytes + size > self.limits.max_document_bytes
                || out.len() >= self.limits.max_documents
            {
                ctx.notes.push(format!(
                    "document \"{}\": left out, because the documents together are too large \
                     for one file",
                    def.title
                ));
                report.left_out.push(def.title);
                continue;
            }
            bytes += size;
            if in_title + in_body + in_name > 0 {
                ctx.notes.push(format!(
                    "document \"{}\": a secret was removed from the text",
                    def.title
                ));
            }
            out.push(def);
        }
        report.included = out.len();
        if report.included > 0 {
            ctx.notes.push(format!(
                "{} Knowledge Base document(s) are in the file as they were written; read them \
                 before sharing it",
                report.included
            ));
        }
        Ok((out, report))
    }
}

/// Never more readers than before: who is not in the file is dropped, and a
/// document whose readers are all gone is for nobody.
fn readers(ctx: &mut Ctx, title: &str, audience: &Audience) -> ReadersDef {
    let found = match audience {
        Audience::Company => return ReadersDef::Company,
        Audience::Department { department } => {
            let key = department.and_then(|d| ctx.keys.departments.get(&d.to_string()));
            match key {
                Some(key) => return ReadersDef::Department(key.clone()),
                None => Vec::new(),
            }
        }
        Audience::Employees { employees } => {
            let keys: Vec<String> = employees
                .iter()
                .filter_map(|e| ctx.keys.employees.get(&e.to_string()).cloned())
                .collect();
            if keys.len() < employees.len() {
                ctx.notes.push(format!(
                    "document \"{title}\": readers who are retired were not exported"
                ));
            }
            keys
        }
    };
    if found.is_empty() {
        ctx.notes.push(format!(
            "document \"{title}\": nobody can read it until you choose readers"
        ));
    }
    ReadersDef::Employees(found)
}
