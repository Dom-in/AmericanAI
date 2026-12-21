//! What an employee keeps in memory (aai-memory, the employee's own scope):
//! the lessons from reviews and the notes its memory tool wrote. The owner
//! can read, correct and delete each one, or make the employee forget
//! everything.
//!
//! Deleting is real: `MemoryService::forget` removes the row, its version
//! history, its vectors, its keyword index entry and a lesson's provenance
//! (by cascade and trigger, migrations 0008 and 0025). Editing keeps the
//! earlier wording in the memory's version history until it is deleted.
//!
//! Every change is a human decision, authorised as `employee.update` on the
//! employee and put on the audit trail before it is made; a change that does
//! not go through is recorded as failed.

use crate::AppCore;
use aai_core::id::EmployeeId;
use aai_core::{CoreError, CoreResult};
use aai_memory::{Kind, ListFilter, Memory, MemoryId, MemoryPatch, Scope, SourceKind};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Memories listed at most; the total is always reported.
pub const MEMORY_LIST_LIMIT: u32 = 500;

/// Where a memory came from, as the editor shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MemorySourceView {
    pub kind: SourceKind,
    pub reference: String,
}

/// One memory of the employee.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EmployeeMemoryItem {
    pub id: MemoryId,
    pub kind: Kind,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub source: MemorySourceView,
    /// Further sources merged into it.
    pub more_sources: usize,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// 1, then one more per edit.
    pub version: u32,
    /// Replaced by a newer memory: kept, but not used.
    pub superseded: bool,
    /// Past its expiry: kept until the next clean-up, but not used.
    pub expired: bool,
    pub access_count: u64,
    pub last_accessed_at: Option<DateTime<Utc>>,
}

impl EmployeeMemoryItem {
    fn from_memory(m: Memory, now: DateTime<Utc>) -> Self {
        Self {
            id: m.id,
            kind: m.kind,
            expired: m.is_expired_at(now),
            superseded: m.superseded_by.is_some(),
            more_sources: m.additional_sources.len(),
            source: MemorySourceView {
                kind: m.source.kind,
                reference: m.source.reference,
            },
            title: m.title,
            content: m.content,
            tags: m.tags,
            created_at: m.created_at,
            updated_at: m.updated_at,
            version: m.version,
            access_count: m.access_count,
            last_accessed_at: m.last_accessed_at,
        }
    }
}

/// Everything the employee keeps, newest first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EmployeeMemory {
    pub employee: EmployeeId,
    pub items: Vec<EmployeeMemoryItem>,
    /// How many memories the employee has in all; more than `items` when
    /// the list was cut at [`MEMORY_LIST_LIMIT`].
    pub total: u64,
}

/// A correction from the editor. `None` leaves a field as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct MemoryEdit {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
}

impl AppCore {
    /// The employee's memories (its own scope), newest first, including
    /// replaced and expired ones that are still stored. Only for a signed-in
    /// person who may see the employee (`employee.view`).
    pub async fn employee_memory(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<EmployeeMemory> {
        let resource = self.memory_resource(employee).await?;
        self.security
            .require(actor, Action::EmployeeView, &resource)
            .await?;
        let page = self
            .learning
            .memory()
            .list(ListFilter {
                scopes: vec![Scope::Employee(employee)],
                include_superseded: true,
                include_expired: true,
                limit: MEMORY_LIST_LIMIT,
                ..Default::default()
            })
            .await?;
        let now = aai_core::now();
        Ok(EmployeeMemory {
            employee,
            total: page.total,
            items: page
                .items
                .into_iter()
                .map(|m| EmployeeMemoryItem::from_memory(m, now))
                .collect(),
        })
    }

    /// Correct the title or text of one of the employee's memories. Human
    /// only, authorised and audited. The memory policy still applies (no
    /// credentials, nothing empty).
    pub async fn employee_memory_update(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        memory: MemoryId,
        edit: MemoryEdit,
    ) -> CoreResult<EmployeeMemoryItem> {
        let resource = self.memory_resource(employee).await?;
        if edit.content.as_deref().is_some_and(|c| c.trim().is_empty()) {
            return Err(CoreError::Invalid(
                "a memory cannot be empty; delete it instead".into(),
            ));
        }
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &resource,
                json!({ "memory": "edit", "memory_id": memory.to_string() }),
            )
            .await?;
        let outcome = async {
            self.own_memory(employee, memory).await?;
            let updated = self
                .learning
                .memory()
                .update(
                    memory,
                    MemoryPatch {
                        title: edit.title,
                        content: edit.content,
                        ..Default::default()
                    },
                )
                .await?;
            Ok(EmployeeMemoryItem::from_memory(updated, aai_core::now()))
        }
        .await;
        self.audit_memory_failure(actor, &resource, "edit", outcome.as_ref().err())
            .await;
        outcome
    }

    /// Delete one of the employee's memories for good. Human only,
    /// authorised and audited.
    pub async fn employee_memory_delete(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        memory: MemoryId,
    ) -> CoreResult<()> {
        let resource = self.memory_resource(employee).await?;
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &resource,
                json!({ "memory": "delete", "memory_id": memory.to_string() }),
            )
            .await?;
        let outcome = async {
            let m = self.own_memory(employee, memory).await?;
            if self.learning.memory().forget(memory).await? {
                tracing::info!(employee = %employee, memory = %memory, kind = %m.kind.as_str(), "memory deleted by the owner");
                Ok(())
            } else {
                Err(CoreError::not_found("memory", memory))
            }
        }
        .await;
        self.audit_memory_failure(actor, &resource, "delete", outcome.as_ref().err())
            .await;
        outcome
    }

    /// Delete everything the employee keeps in its own memory, lessons
    /// included. Returns how many memories were deleted. The learning switch
    /// is left as it is. Human only, authorised and audited.
    pub async fn employee_memory_forget_all(
        &self,
        actor: &Actor,
        employee: EmployeeId,
    ) -> CoreResult<u64> {
        let resource = self.memory_resource(employee).await?;
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &resource,
                json!({ "memory": "forget_all" }),
            )
            .await?;
        let outcome = async {
            // Lessons out of use and the history of all of them go too.
            self.learning
                .erase_learned(aai_tasks::Actor::Owner, employee)
                .await?;
            self.learning
                .memory()
                .forget_scope(Scope::Employee(employee))
                .await
                .map_err(CoreError::from)
        }
        .await;
        match &outcome {
            Ok(removed) => {
                tracing::info!(employee = %employee, removed, "employee memory forgotten by the owner");
            }
            Err(e) => {
                self.audit_memory_failure(actor, &resource, "forget_all", Some(e))
                    .await
            }
        }
        outcome
    }

    /// What the security service decides on. It refuses anyone who is not a
    /// signed-in person with the right role, and audits the refusal.
    async fn memory_resource(&self, employee: EmployeeId) -> CoreResult<Resource> {
        let e = self.org.get_employee(employee).await?;
        Ok(Resource::Employee {
            company: e.company_id,
            employee: Some(employee),
        })
    }

    /// The memory, if it is in the employee's own scope; not found otherwise
    /// (so another employee's or company's memory cannot be reached this way).
    async fn own_memory(&self, employee: EmployeeId, memory: MemoryId) -> CoreResult<Memory> {
        match self.learning.memory().get(memory).await? {
            Some(m) if m.scope == Scope::Employee(employee) => Ok(m),
            _ => Err(CoreError::not_found("memory", memory)),
        }
    }

    async fn audit_memory_failure(
        &self,
        actor: &Actor,
        resource: &Resource,
        change: &str,
        error: Option<&CoreError>,
    ) {
        let Some(e) = error else { return };
        let entry = AuditEntry::new(
            actor,
            Action::EmployeeUpdate,
            resource,
            AuditOutcome::Failed,
        )
        .with_reason(e.to_string())
        .with_details(json!({ "memory": change }));
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, change, "could not record that a memory change was not applied");
        }
    }
}
