//! Export and import of memories as a versioned JSON document.
//!
//! The document is the portable form of an organisation's knowledge: it holds
//! everything except vectors, which are derived data tied to an embedder and
//! are recomputed on import.

use crate::error::{MemoryError, MemoryResult};
use crate::model::{Memory, MemoryId, MemoryVersion, Scope};
use crate::policy::{RejectReason, find_secret, redact_probable};
use crate::service::{
    DuplicateMatch, MemoryService, absorb_metadata, check_source, check_tags, check_unit,
    embedding_text, now, redact_source,
};
use crate::store::Filter;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Value of [`ExportDocument::format`].
pub const EXPORT_FORMAT: &str = "americanai.memory.export";
/// The document version this build writes and the highest it reads.
pub const EXPORT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportDocument {
    pub format: String,
    pub version: u32,
    pub exported_at: DateTime<Utc>,
    /// The scopes that were exported; empty for a full export.
    pub scopes: Vec<Scope>,
    /// Oldest first. Includes superseded and expired memories.
    pub memories: Vec<ExportedMemory>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportedMemory {
    pub memory: Memory,
    /// Prior versions, oldest first.
    #[serde(default)]
    pub history: Vec<MemoryVersion>,
}

/// Why an entry of an import was not stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RejectedImport {
    pub id: MemoryId,
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportReport {
    /// Stored as new memories, keeping their ids, timestamps and history.
    pub created: usize,
    /// Already known (same or near-identical content in the same scope): the
    /// existing memory was strengthened and received the imported sources.
    pub duplicates: usize,
    /// A memory with the same id already exists; left untouched.
    pub skipped_existing: usize,
    pub rejected: Vec<RejectedImport>,
}

impl MemoryService {
    /// Export the given scopes. To export a whole company, pass the company
    /// and shared scopes plus the scopes of its departments, employees,
    /// projects and tasks (this crate does not know the organisation chart).
    pub async fn export(&self, scopes: &[Scope]) -> MemoryResult<ExportDocument> {
        if scopes.is_empty() {
            return Err(MemoryError::Invalid(
                "export needs at least one scope; use export_all for everything".into(),
            ));
        }
        self.export_filtered(scopes).await
    }

    /// Export every memory in the database.
    pub async fn export_all(&self) -> MemoryResult<ExportDocument> {
        self.export_filtered(&[]).await
    }

    async fn export_filtered(&self, scopes: &[Scope]) -> MemoryResult<ExportDocument> {
        let exported_at = now();
        let filter = Filter {
            scopes,
            kinds: &[],
            tags: &[],
            include_superseded: true,
            include_expired: true,
            now: exported_at,
        };
        let mut memories = Vec::new();
        for memory in self.store.all(&filter).await? {
            let history = self.store.history(memory.id).await?;
            memories.push(ExportedMemory { memory, history });
        }
        Ok(ExportDocument {
            format: EXPORT_FORMAT.to_string(),
            version: EXPORT_VERSION,
            exported_at,
            scopes: scopes.to_vec(),
            memories,
        })
    }

    /// Import a document produced by [`MemoryService::export`].
    ///
    /// Imported content goes through the same gates as `remember`: the storage
    /// policy (so a document cannot smuggle credentials or junk into memory)
    /// and de-duplication against the live memories of the target scope.
    /// Entries whose id already exists are skipped, which makes importing the
    /// same document twice a no-op. Superseded entries keep their link when
    /// the replacing memory is part of the import or already present.
    pub async fn import(&self, doc: &ExportDocument) -> MemoryResult<ImportReport> {
        if doc.format != EXPORT_FORMAT {
            return Err(MemoryError::UnsupportedExport(format!(
                "unknown format {:?}",
                doc.format
            )));
        }
        if doc.version == 0 || doc.version > EXPORT_VERSION {
            return Err(MemoryError::UnsupportedExport(format!(
                "document version {} (this build reads up to {EXPORT_VERSION})",
                doc.version
            )));
        }
        let now = now();
        let mut report = ImportReport::default();
        // Where each imported id ended up (itself, or the memory it duplicated).
        let mut resolved: HashMap<MemoryId, MemoryId> = HashMap::new();
        let mut pending_links: Vec<(MemoryId, MemoryId)> = Vec::new();
        let mut seen: HashSet<MemoryId> = HashSet::new();

        for entry in &doc.memories {
            let m = &redacted(&entry.memory);
            if !seen.insert(m.id) {
                reject(&mut report, m, "duplicate id within the document");
                continue;
            }
            if self.store.get(m.id).await?.is_some() {
                report.skipped_existing += 1;
                resolved.insert(m.id, m.id);
                continue;
            }
            if let Err(e) = self.validate_import(entry) {
                reject(&mut report, m, &e.to_string());
                continue;
            }

            let live = m.superseded_by.is_none() && !m.is_expired_at(now);
            if live {
                let vector = self.embed_text(&embedding_text(&m.title, &m.content)).await;
                if let Some(found) = self.find_duplicate(m, vector.as_deref(), now).await? {
                    let (DuplicateMatch::Same(existing) | DuplicateMatch::Extends(existing)) =
                        found;
                    let existing_id = existing.id;
                    let mut existing = existing;
                    // Imports never rewrite existing content; only provenance
                    // and weight flow into the memory that is already here.
                    absorb_metadata(&mut existing, m, self.config.duplicate_importance_bump);
                    self.store.update(&existing, None).await?;
                    resolved.insert(m.id, existing_id);
                    report.duplicates += 1;
                    continue;
                }
            }

            let mut stored = m.clone();
            stored.superseded_by = None;
            self.store.insert(&stored).await?;
            for v in &entry.history {
                let v = MemoryVersion {
                    title: redact_probable(&v.title),
                    content: redact_probable(&v.content),
                    ..v.clone()
                };
                self.store.insert_version(stored.id, &v).await?;
            }
            self.refresh_vector(&stored, now).await?;
            resolved.insert(m.id, m.id);
            report.created += 1;
            if let Some(target) = m.superseded_by {
                pending_links.push((m.id, target));
            }
        }

        for (old, target) in pending_links {
            let target = match resolved.get(&target) {
                Some(t) => Some(*t),
                None => self.store.get(target).await?.map(|t| t.id),
            };
            match target {
                Some(t) if t != old => {
                    self.store.set_superseded(old, Some(t)).await?;
                }
                _ => {
                    // The replacement is unavailable. Storing the memory as live
                    // would resurrect knowledge that had been replaced, so it is dropped.
                    if let Some(m) = self.store.get(old).await? {
                        self.store.delete(old).await?;
                        report.created -= 1;
                        reject(
                            &mut report,
                            &m,
                            "superseded by a memory that is not available",
                        );
                    }
                }
            }
        }
        Ok(report)
    }

    fn validate_import(&self, entry: &ExportedMemory) -> MemoryResult<()> {
        let m = &entry.memory;
        if m.title.trim().is_empty() {
            return Err(MemoryError::Invalid("title is empty".into()));
        }
        self.check_policy(&m.title, &m.content)?;
        check_unit("importance", m.importance)?;
        check_unit("confidence", m.confidence)?;
        for s in m.all_sources() {
            check_source(s)?;
        }
        check_tags(&m.tags)?;
        for v in &entry.history {
            if let Some(what) = find_secret(&v.title).or_else(|| find_secret(&v.content)) {
                return Err(MemoryError::Rejected(RejectReason::ContainsSecret(
                    what.to_string(),
                )));
            }
            check_tags(&v.tags)?;
        }
        if m.version == 0 {
            return Err(MemoryError::Invalid("version must be at least 1".into()));
        }
        Ok(())
    }
}

/// The memory with probable secrets hidden, as `remember` stores it.
fn redacted(m: &Memory) -> Memory {
    Memory {
        title: redact_probable(&m.title),
        content: redact_probable(&m.content),
        source: redact_source(m.source.clone()),
        additional_sources: m
            .additional_sources
            .iter()
            .cloned()
            .map(redact_source)
            .collect(),
        ..m.clone()
    }
}

fn reject(report: &mut ImportReport, m: &Memory, reason: &str) {
    report.rejected.push(RejectedImport {
        id: m.id,
        title: m.title.clone(),
        reason: reason.to_string(),
    });
}
