//! Exporting one company to a bundle.

use futures::TryStreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::SqlitePool;
use std::collections::BTreeMap;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use super::{
    COMPANY_DATA_NOT_EXPORTED, COMPANY_EXPORT_FORMAT, COMPANY_EXPORT_VERSION, COMPANY_TABLES,
    decode_typed, typed_select_list,
};
use crate::backup::APP_VERSION;
use crate::control::Control;
use crate::dbfile::{quote_ident, table_columns};
use crate::error::{BackupError, BackupResult};
use crate::fsutil::{RemoveOnDrop, exists, sibling_with_suffix, sync_dir};
use crate::schema::applied_migrations;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanyExportReport {
    pub path: PathBuf,
    pub company_id: String,
    pub company_name: String,
    pub size_bytes: u64,
    /// Rows written per table.
    pub rows: BTreeMap<String, u64>,
    /// Tables and data that are not in the bundle, each with the reason.
    pub not_included: Vec<String>,
}

/// Write company `company_id` to a new bundle file at `dest`.
///
/// All tables are read inside one read transaction, so the bundle is a
/// consistent snapshot even while the application keeps working. The file is
/// written under a temporary name and renamed when complete; `dest` must not
/// exist. Memory use does not grow with the amount of data.
pub async fn export_company(
    pool: &SqlitePool,
    company_id: &str,
    dest: &Path,
    control: &Control,
) -> BackupResult<CompanyExportReport> {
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

    // Schema metadata first (it does not change while the application runs)...
    let schema = applied_migrations(pool).await?;
    let mut not_included: Vec<String> = COMPANY_DATA_NOT_EXPORTED
        .iter()
        .map(|(what, why)| format!("{what}: {why}"))
        .collect();
    let mut tables: Vec<(&'static str, Vec<String>)> = Vec::new();
    for spec in COMPANY_TABLES {
        let columns = table_columns(pool, spec.name).await?;
        if columns.is_empty() {
            not_included.push(format!(
                "{}: the table does not exist in this database",
                spec.name
            ));
        } else {
            tables.push((spec.name, columns));
        }
    }

    // ...then one read transaction = one consistent view across all tables.
    let mut tx = pool.begin().await?;
    let name: Option<(String,)> = sqlx::query_as("SELECT name FROM companies WHERE id = ?1")
        .bind(company_id)
        .fetch_optional(&mut *tx)
        .await?;
    let Some((company_name,)) = name else {
        return Err(BackupError::NotFound {
            entity: "company",
            id: company_id.to_string(),
        });
    };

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

    let header = serde_json::json!({
        "format": COMPANY_EXPORT_FORMAT,
        "version": COMPANY_EXPORT_VERSION,
        "exported_at": aai_core::now(),
        "app_version": APP_VERSION,
        "schema": schema,
        "company_id": company_id,
    });
    // Header fields first, then "not_included" and "tables" appended by hand
    // so rows can be streamed.
    let mut head = serde_json::to_string(&header)?;
    head.pop();
    out.write_all(head.as_bytes()).map_err(write_err)?;

    out.write_all(
        format!(
            ",\"not_included\":{},\"tables\":{{",
            serde_json::to_string(&not_included)?
        )
        .as_bytes(),
    )
    .map_err(write_err)?;

    let mut rows_written: BTreeMap<String, u64> = BTreeMap::new();
    for (table_index, (table, columns)) in tables.iter().enumerate() {
        control.check()?;
        let spec = super::find_table(table)
            .ok_or_else(|| BackupError::Internal(format!("no export rule for {table}")))?;
        let sql = format!(
            "SELECT {} FROM {} WHERE {} ORDER BY {}",
            typed_select_list(columns),
            quote_ident(table),
            spec.filter,
            spec.order_by
        );
        if table_index > 0 {
            out.write_all(b",").map_err(write_err)?;
        }
        out.write_all(format!("{}:[", serde_json::to_string(table)?).as_bytes())
            .map_err(write_err)?;
        let mut count = 0u64;
        {
            let mut rows = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(company_id)
                .fetch(&mut *tx);
            while let Some(row) = rows.try_next().await? {
                if count.is_multiple_of(1024) {
                    control.check()?;
                }
                let mut object = serde_json::Map::with_capacity(columns.len());
                for (i, column) in columns.iter().enumerate() {
                    object.insert(column.clone(), decode_typed(&row, i, table, column)?);
                }
                if count > 0 {
                    out.write_all(b",").map_err(write_err)?;
                }
                serde_json::to_writer(&mut out, &object)?;
                count += 1;
            }
        }
        if *table == super::EMPLOYEE_ORIGINS {
            // Say it for every employee: a missing row then means a cut file.
            let by_hand: Vec<(String, String)> = sqlx::query_as(
                "SELECT id, created_at FROM employees WHERE company_id = ?1 \
                 AND id NOT IN (SELECT employee_id FROM employee_package_origins) \
                 ORDER BY created_at, id",
            )
            .bind(company_id)
            .fetch_all(&mut *tx)
            .await?;
            for (employee, hired_at) in by_hand {
                let object: serde_json::Map<String, Value> = columns
                    .iter()
                    .map(|c| {
                        let v = match c.as_str() {
                            "employee_id" => employee.clone(),
                            "package_id" => super::NO_PACKAGE.to_string(),
                            "hired_at" => hired_at.clone(),
                            _ => String::new(),
                        };
                        (c.clone(), Value::String(v))
                    })
                    .collect();
                if count > 0 {
                    out.write_all(b",").map_err(write_err)?;
                }
                serde_json::to_writer(&mut out, &object)?;
                count += 1;
            }
        }
        out.write_all(b"]").map_err(write_err)?;
        rows_written.insert(table.to_string(), count);
    }
    out.write_all(b"}}\n").map_err(write_err)?;
    tx.commit().await?;

    let file = out.into_inner().map_err(|e| write_err(e.into_error()))?;
    file.sync_all().map_err(write_err)?;
    let size_bytes = file.metadata().map_err(write_err)?.len();
    drop(file);
    control.check()?;
    if exists(dest) {
        return Err(BackupError::Invalid(format!(
            "{} already exists",
            dest.display()
        )));
    }
    std::fs::rename(partial.path(), dest).map_err(|e| BackupError::io_at("publish", dest, e))?;
    partial.disarm();
    sync_dir(parent).map_err(|e| BackupError::io_at("sync directory", parent, e))?;

    Ok(CompanyExportReport {
        path: dest.to_path_buf(),
        company_id: company_id.to_string(),
        company_name,
        size_bytes,
        rows: rows_written,
        not_included,
    })
}
