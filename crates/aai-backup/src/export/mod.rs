//! Portable exports, separate from full backups.
//!
//! # Company bundle (`americanai.company-export`, version 1)
//!
//! [`export_company`] writes one company to a single JSON document and
//! [`import_company`] loads such a document as a **new** company. The format:
//!
//! ```json
//! {
//!   "format": "americanai.company-export",
//!   "version": 1,
//!   "exported_at": "2026-12-17T10:00:00Z",
//!   "app_version": "0.1.0",
//!   "schema": [ { "version": 1, "description": "foundation", "checksum": "…" } ],
//!   "company_id": "<uuid of the company in the source database>",
//!   "not_included": [ "memory_vectors", "…" ],
//!   "tables": {
//!     "companies":   [ { "<column>": <value>, … } ],
//!     "departments": [ … ],
//!     "…": [ … ]
//!   }
//! }
//! ```
//!
//! Each table is an array of rows; each row maps column names to the stored
//! value (JSON string, number or `null`; JSON-typed columns stay strings
//! exactly as stored). Tables appear in the order of [`COMPANY_TABLES`];
//! `tables` is always the last key. Auto-increment sequence columns are
//! exported for ordering only and are regenerated on import.
//!
//! On import every row id is replaced with a fresh UUID and **every
//! occurrence** of an old id - in reference columns, in participant strings
//! such as `employee:<id>`, inside JSON documents and inside free text - is
//! rewritten to the new one, so the imported company is self-contained and
//! shares no row with existing data. References to things a bundle does not
//! carry (provider accounts, agent runs, git repositories) are left as they
//! are and simply point at nothing on another machine.
//!
//! # Plain exports
//!
//! [`export_tasks`] and [`export_events`] write task lists and the
//! event/audit log as CSV or JSON for use outside the application.

mod company;
mod import;
mod remap;
mod tabular;

pub use company::{CompanyExportReport, export_company};
pub use import::{ImportOptions, ImportReport, import_company};
pub use tabular::{
    EventExportFilter, TabularExportReport, TabularFormat, export_events, export_tasks,
};

use serde_json::Value;
use sqlx::Row;
use sqlx::sqlite::SqliteRow;

use crate::dbfile::quote_ident;
use crate::error::{BackupError, BackupResult};

/// Value of the bundle's `format` field.
pub const COMPANY_EXPORT_FORMAT: &str = "americanai.company-export";
/// Highest bundle version this build writes and reads.
pub const COMPANY_EXPORT_VERSION: u32 = 1;

/// The table that records which package an employee was hired from.
pub(crate) const EMPLOYEE_ORIGINS: &str = "employee_package_origins";
/// What it records when a bundle does not say (aai-jobs `UNKNOWN_PACKAGE`):
/// nothing is ever granted to this id, so the employee gets no website.
pub const UNKNOWN_PACKAGE: &str = "unknown:import";
/// The row an export writes for an employee hired without a package, so a
/// bundle always says it. Never stored: an employee with no row in the
/// table was hired without a package.
pub const NO_PACKAGE: &str = "none:no-package";

/// How one table takes part in a company bundle.
#[derive(Debug, Clone, Copy)]
pub struct CompanyTable {
    pub name: &'static str,
    /// SQL condition selecting the company's rows; `?1` is the company id.
    pub(crate) filter: &'static str,
    /// Column holding the row's own id, replaced with a fresh UUID on import.
    pub(crate) id_column: Option<&'static str>,
    /// Auto-increment column: exported for ordering, regenerated on import.
    pub(crate) serial_column: Option<&'static str>,
    pub(crate) order_by: &'static str,
}

const TASKS_OF_COMPANY: &str = "task_id IN (SELECT id FROM tasks WHERE company_id = ?1)";
const MEMORY_SCOPE: &str = "((scope_level = 'company' AND scope_id = ?1)
    OR (scope_level = 'department' AND scope_id IN (SELECT id FROM departments WHERE company_id = ?1))
    OR (scope_level = 'employee' AND scope_id IN (SELECT id FROM employees WHERE company_id = ?1))
    OR (scope_level = 'project' AND scope_id IN (SELECT id FROM projects WHERE company_id = ?1))
    OR (scope_level = 'task' AND scope_id IN (SELECT id FROM tasks WHERE company_id = ?1)))";
const MEMORIES_OF_COMPANY: &str = "memory_id IN (SELECT id FROM memories WHERE ((scope_level = 'company' AND scope_id = ?1)
    OR (scope_level = 'department' AND scope_id IN (SELECT id FROM departments WHERE company_id = ?1))
    OR (scope_level = 'employee' AND scope_id IN (SELECT id FROM employees WHERE company_id = ?1))
    OR (scope_level = 'project' AND scope_id IN (SELECT id FROM projects WHERE company_id = ?1))
    OR (scope_level = 'task' AND scope_id IN (SELECT id FROM tasks WHERE company_id = ?1))))";
const CHANNELS_OF_COMPANY: &str =
    "channel_id IN (SELECT id FROM comms_channels WHERE company_id = ?1)";

/// The tables a company bundle carries, in export and import order. A table
/// that does not exist in the database being exported is skipped and listed
/// in the bundle's `not_included`.
pub const COMPANY_TABLES: &[CompanyTable] = &[
    CompanyTable {
        name: "companies",
        filter: "id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "id",
    },
    CompanyTable {
        name: "departments",
        filter: "company_id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    CompanyTable {
        name: "employees",
        filter: "company_id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    // Which marketplace package an employee was hired from: it limits the
    // websites their runs may reach (aai-workforce `net_scopes`).
    CompanyTable {
        name: EMPLOYEE_ORIGINS,
        filter: "employee_id IN (SELECT id FROM employees WHERE company_id = ?1)",
        id_column: None,
        serial_column: None,
        order_by: "employee_id",
    },
    CompanyTable {
        name: "projects",
        filter: "company_id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    CompanyTable {
        name: "task_milestones",
        filter: "company_id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    CompanyTable {
        name: "task_custom_statuses",
        filter: "company_id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    CompanyTable {
        name: "tasks",
        filter: "company_id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    CompanyTable {
        name: "task_dependencies",
        filter: TASKS_OF_COMPANY,
        id_column: None,
        serial_column: None,
        order_by: "task_id, depends_on_id",
    },
    CompanyTable {
        name: "task_dependency_overrides",
        filter: TASKS_OF_COMPANY,
        id_column: None,
        serial_column: None,
        order_by: "task_id, depends_on_id",
    },
    CompanyTable {
        name: "task_status_history",
        filter: TASKS_OF_COMPANY,
        id_column: None,
        serial_column: Some("seq"),
        order_by: "seq",
    },
    CompanyTable {
        name: "task_links",
        filter: TASKS_OF_COMPANY,
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    CompanyTable {
        name: "task_saved_views",
        filter: "company_id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    CompanyTable {
        name: "memories",
        filter: MEMORY_SCOPE,
        id_column: Some("id"),
        serial_column: Some("seq"),
        order_by: "seq",
    },
    CompanyTable {
        name: "memory_versions",
        filter: MEMORIES_OF_COMPANY,
        id_column: None,
        serial_column: None,
        order_by: "memory_id, version",
    },
    CompanyTable {
        name: "comms_channels",
        filter: "company_id = ?1",
        id_column: Some("id"),
        serial_column: None,
        order_by: "created_at, id",
    },
    CompanyTable {
        name: "comms_members",
        filter: CHANNELS_OF_COMPANY,
        id_column: None,
        serial_column: None,
        order_by: "channel_id, participant",
    },
    CompanyTable {
        name: "comms_messages",
        filter: CHANNELS_OF_COMPANY,
        id_column: Some("id"),
        serial_column: Some("seq"),
        order_by: "seq",
    },
];

/// Company-related data that a bundle deliberately does not carry, with the reason.
pub const COMPANY_DATA_NOT_EXPORTED: &[(&str, &str)] = &[
    (
        "memory_vectors",
        "embeddings are derived data; they are recomputed from the imported memories",
    ),
    (
        "comms_read_state, comms_inbox, comms_presence, comms_summaries",
        "per-participant and derived channel state keyed to message sequence numbers",
    ),
    (
        "knowledge_documents, knowledge_readers, knowledge_passages, knowledge_handed_over",
        "Knowledge Base documents are checked and indexed when they are added; the company setup \
         file carries them (aai-bundle), and so does a full backup",
    ),
    ("notifications", "owner notifications are transient"),
    (
        "events",
        "the audit log is installation-wide; use export_events",
    ),
    (
        "agent_runs, run_messages, tool_executions, handovers",
        "in-flight agent state is not portable; an imported company starts with no running agents",
    ),
    (
        "tool_approvals, tool_approval_edits, tool_audit, model_usage, router_model_stats",
        "audit and usage records belong to the installation that produced them",
    ),
    (
        "provider_accounts, models, git_*, mcp_*, bridge_*",
        "machine-specific connections whose credentials are not exportable",
    ),
    (
        "conversations",
        "workspace chats are not owned by a company",
    ),
    (
        "workspace files",
        "files live in data roots and are covered by full backups",
    ),
];

pub(crate) fn find_table(name: &str) -> Option<&'static CompanyTable> {
    COMPANY_TABLES.iter().find(|t| t.name == name)
}

/// `typeof(c), c` for every column: lets each cell be decoded by its actual
/// storage class rather than by the column's declared type.
pub(crate) fn typed_select_list(columns: &[String]) -> String {
    columns
        .iter()
        .map(|c| format!("typeof({q}), {q}", q = quote_ident(c)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Decode the `index`-th column of a row selected with [`typed_select_list`].
pub(crate) fn decode_typed(
    row: &SqliteRow,
    index: usize,
    table: &str,
    column: &str,
) -> BackupResult<Value> {
    let storage: String = row.try_get(index * 2)?;
    let at = index * 2 + 1;
    Ok(match storage.as_str() {
        "null" => Value::Null,
        "integer" => Value::from(row.try_get::<i64, _>(at)?),
        "real" => {
            let v: f64 = row.try_get(at)?;
            serde_json::Number::from_f64(v)
                .map(Value::Number)
                .ok_or_else(|| {
                    BackupError::Invalid(format!(
                        "{table}.{column} holds a non-finite number, which cannot be exported"
                    ))
                })?
        }
        "text" => Value::String(row.try_get::<String, _>(at)?),
        other => {
            return Err(BackupError::Invalid(format!(
                "{table}.{column} holds a {other} value, which cannot be exported"
            )));
        }
    })
}
