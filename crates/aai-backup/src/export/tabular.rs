//! Plain exports of task lists and the event/audit log, as CSV or JSON.

use chrono::{DateTime, Utc};
use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::SqlitePool;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use super::decode_typed;
use crate::control::Control;
use crate::error::{BackupError, BackupResult};
use crate::fsutil::{RemoveOnDrop, exists, sibling_with_suffix, sync_dir};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabularFormat {
    /// RFC 4180 CSV: UTF-8 with a byte-order mark (so spreadsheet programs
    /// detect the encoding), CRLF line ends, a header row. Cells that a
    /// spreadsheet would execute as a formula (starting with `=`, `+`, `-`,
    /// `@`, tab or carriage return) are prefixed with an apostrophe; use JSON
    /// when exact values matter.
    Csv,
    /// A JSON array of objects with the exact stored values.
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabularExportReport {
    pub path: PathBuf,
    pub rows: u64,
    pub size_bytes: u64,
}

/// Which events to export. Bounds are inclusive start, exclusive end.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventExportFilter {
    pub from: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    /// Event kinds (snake_case, as stored); empty means all.
    #[serde(default)]
    pub kinds: Vec<String>,
}

const TASK_COLUMNS: &[&str] = &[
    "id",
    "company_id",
    "company",
    "project_id",
    "project",
    "parent_id",
    "department_id",
    "department",
    "assignee_id",
    "assignee",
    "title",
    "description",
    "priority",
    "status",
    "deadline",
    "created_at",
    "updated_at",
    "completed_at",
];

const TASK_SELECT: &str = "SELECT t.id, t.company_id, c.name AS company, t.project_id, p.name AS project, t.parent_id, t.department_id,
        d.name AS department, t.assignee_id, e.name AS assignee, t.title, t.description, t.priority, t.status, t.deadline,
        t.created_at, t.updated_at, t.completed_at
     FROM tasks t
     LEFT JOIN companies c ON c.id = t.company_id
     LEFT JOIN projects p ON p.id = t.project_id
     LEFT JOIN departments d ON d.id = t.department_id
     LEFT JOIN employees e ON e.id = t.assignee_id";

const EVENT_COLUMNS: &[&str] = &["id", "at", "kind", "summary", "payload"];

/// Export tasks (of one company, or of all companies) to a new file at `dest`.
pub async fn export_tasks(
    pool: &SqlitePool,
    company_id: Option<&str>,
    format: TabularFormat,
    dest: &Path,
    control: &Control,
) -> BackupResult<TabularExportReport> {
    let mut binds = Vec::new();
    let mut sql = format!("SELECT * FROM ({TASK_SELECT}");
    if let Some(id) = company_id {
        sql.push_str(" WHERE t.company_id = ?");
        binds.push(id.to_string());
    }
    sql.push_str(" ORDER BY t.company_id, t.created_at, t.id)");
    export_rows(pool, &sql, binds, TASK_COLUMNS, format, dest, control).await
}

/// Export the durable event/audit log, oldest first, to a new file at `dest`.
pub async fn export_events(
    pool: &SqlitePool,
    filter: &EventExportFilter,
    format: TabularFormat,
    dest: &Path,
    control: &Control,
) -> BackupResult<TabularExportReport> {
    let mut conditions = Vec::new();
    let mut binds = Vec::new();
    if let Some(from) = filter.from {
        conditions.push("at >= ?".to_string());
        binds.push(aai_storage::ts(from));
    }
    if let Some(until) = filter.until {
        conditions.push("at < ?".to_string());
        binds.push(aai_storage::ts(until));
    }
    if !filter.kinds.is_empty() {
        conditions.push(format!(
            "kind IN ({})",
            vec!["?"; filter.kinds.len()].join(", ")
        ));
        binds.extend(filter.kinds.iter().cloned());
    }
    let mut sql = "SELECT id, at, kind, summary, payload FROM events".to_string();
    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }
    sql.push_str(" ORDER BY at, id");
    export_rows(pool, &sql, binds, EVENT_COLUMNS, format, dest, control).await
}

/// Stream the rows of `inner_sql` (which yields exactly `columns`) to `dest`.
async fn export_rows(
    pool: &SqlitePool,
    inner_sql: &str,
    binds: Vec<String>,
    columns: &[&str],
    format: TabularFormat,
    dest: &Path,
    control: &Control,
) -> BackupResult<TabularExportReport> {
    if exists(dest) {
        return Err(BackupError::Invalid(format!(
            "{} already exists",
            dest.display()
        )));
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            BackupError::Invalid(format!("{} has no parent directory", dest.display()))
        })?;
    std::fs::create_dir_all(parent)
        .map_err(|e| BackupError::io_at("create directory", parent, e))?;
    let partial_path =
        sibling_with_suffix(dest, &format!(".partial-{}", uuid::Uuid::now_v7().simple()));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&partial_path)
        .map_err(|e| BackupError::io_at("create", &partial_path, e))?;
    let mut partial = RemoveOnDrop::file(partial_path);
    let mut out = BufWriter::new(file);
    let write_err = |e: std::io::Error| BackupError::io_at("write", dest, e);

    let owned: Vec<String> = columns.iter().map(|c| c.to_string()).collect();
    let sql = format!(
        "SELECT {} FROM ({inner_sql})",
        super::typed_select_list(&owned)
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
    for bind in binds {
        query = query.bind(bind);
    }

    match format {
        TabularFormat::Csv => {
            out.write_all(b"\xEF\xBB\xBF").map_err(write_err)?;
            write_csv_row(
                &mut out,
                columns.iter().map(|c| Value::String(c.to_string())),
            )
            .map_err(write_err)?;
        }
        TabularFormat::Json => out.write_all(b"[").map_err(write_err)?,
    }
    let mut count = 0u64;
    {
        let mut rows = query.fetch(pool);
        while let Some(row) = rows.try_next().await? {
            if count.is_multiple_of(1024) {
                control.check()?;
            }
            let mut cells = Vec::with_capacity(columns.len());
            for (i, column) in columns.iter().enumerate() {
                cells.push(decode_typed(&row, i, "export", column)?);
            }
            match format {
                TabularFormat::Csv => {
                    write_csv_row(&mut out, cells.into_iter()).map_err(write_err)?
                }
                TabularFormat::Json => {
                    out.write_all(if count == 0 { b"\n" } else { b",\n" })
                        .map_err(write_err)?;
                    let object: serde_json::Map<String, Value> =
                        columns.iter().map(|c| c.to_string()).zip(cells).collect();
                    serde_json::to_writer(&mut out, &object)?;
                }
            }
            count += 1;
        }
    }
    if format == TabularFormat::Json {
        out.write_all(b"\n]\n").map_err(write_err)?;
    }

    let file = out.into_inner().map_err(|e| write_err(e.into_error()))?;
    file.sync_all().map_err(write_err)?;
    let size_bytes = file.metadata().map_err(write_err)?.len();
    drop(file);
    if exists(dest) {
        return Err(BackupError::Invalid(format!(
            "{} already exists",
            dest.display()
        )));
    }
    std::fs::rename(partial.path(), dest).map_err(|e| BackupError::io_at("publish", dest, e))?;
    partial.disarm();
    sync_dir(parent).map_err(|e| BackupError::io_at("sync directory", parent, e))?;
    Ok(TabularExportReport {
        path: dest.to_path_buf(),
        rows: count,
        size_bytes,
    })
}

fn write_csv_row<W: Write>(out: &mut W, cells: impl Iterator<Item = Value>) -> std::io::Result<()> {
    for (i, cell) in cells.enumerate() {
        if i > 0 {
            out.write_all(b",")?;
        }
        let text = match cell {
            Value::Null => String::new(),
            Value::String(s) => s,
            other => other.to_string(),
        };
        out.write_all(csv_cell(&text).as_bytes())?;
    }
    out.write_all(b"\r\n")
}

/// Quote a CSV cell where needed and neutralise spreadsheet formulas.
fn csv_cell(text: &str) -> String {
    let guarded = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{text}")
    } else {
        text.to_string()
    };
    if guarded.contains([',', '"', '\n', '\r'])
        || guarded.starts_with(' ')
        || guarded.ends_with(' ')
    {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_cells_are_quoted_and_formulas_neutralised() {
        assert_eq!(csv_cell("plain"), "plain");
        assert_eq!(csv_cell("a,b"), "\"a,b\"");
        assert_eq!(csv_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_cell("line1\nline2"), "\"line1\nline2\"");
        assert_eq!(csv_cell("=SUM(A1:A9)"), "'=SUM(A1:A9)");
        assert_eq!(csv_cell("@cmd"), "'@cmd");
        assert_eq!(csv_cell("-1,5"), "\"'-1,5\"");
        assert_eq!(csv_cell(""), "");
    }

    #[test]
    fn csv_rows_end_with_crlf_and_render_nulls_as_empty() {
        let mut out = Vec::new();
        write_csv_row(
            &mut out,
            vec![
                Value::from("a"),
                Value::Null,
                Value::from(3),
                Value::from(1.5),
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(out, b"a,,3,1.5\r\n");
    }
}
