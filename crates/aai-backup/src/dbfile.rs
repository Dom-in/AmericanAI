//! Direct work with SQLite database files: the consistent online snapshot,
//! read-only opening of a copy, and integrity checks.
//!
//! Nothing in this crate ever copies the `.db` / `-wal` / `-shm` files of a
//! database by hand. A copy is always produced by SQLite itself with
//! `VACUUM INTO`, which reads the source inside one read transaction and
//! writes a complete, defragmented, single-file database - so the copy is
//! transactionally consistent even while other connections keep writing.

use serde::{Deserialize, Serialize};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use crate::error::{BackupError, BackupResult};

/// Write a consistent copy of the database behind `pool` to `dest`.
/// `dest` must not exist. The copy is fsynced before this returns.
pub(crate) async fn snapshot_into(pool: &SqlitePool, dest: &Path) -> BackupResult<()> {
    if crate::fsutil::exists(dest) {
        return Err(BackupError::Internal(format!(
            "snapshot target {} already exists",
            dest.display()
        )));
    }
    let dest_str = dest
        .to_str()
        .ok_or_else(|| {
            BackupError::Invalid(format!(
                "snapshot path {} is not valid Unicode",
                dest.display()
            ))
        })?
        .to_string();
    sqlx::query("VACUUM INTO ?1")
        .bind(dest_str)
        .execute(pool)
        .await?;
    // Write access is needed to flush a file on Windows.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(dest)
        .map_err(|e| BackupError::io_at("open snapshot", dest, e))?;
    file.sync_all()
        .map_err(|e| BackupError::io_at("sync snapshot", dest, e))?;
    Ok(())
}

/// Open a database copy strictly read-only. `immutable` tells SQLite the file
/// cannot change, so it creates no `-wal`/`-shm`/journal files next to it and
/// takes no locks: the copy is not modified in any way.
pub(crate) async fn open_read_only(path: &Path) -> BackupResult<SqlitePool> {
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .immutable(true)
        .create_if_missing(false);
    Ok(SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await?)
}

/// Open an existing database file read-write without creating it, without
/// changing its journal mode and without running migrations.
pub(crate) async fn open_existing(path: &Path) -> BackupResult<SqlitePool> {
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10));
    Ok(SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await?)
}

/// Result of SQLite's own consistency checks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseCheck {
    /// Messages from `PRAGMA integrity_check`; empty when it reported `ok`.
    pub integrity_errors: Vec<String>,
    /// Rows reported by `PRAGMA foreign_key_check`.
    pub foreign_key_violations: u64,
    /// The first few violations, as `table -> parent table`.
    pub foreign_key_samples: Vec<String>,
}

impl DatabaseCheck {
    pub fn is_ok(&self) -> bool {
        self.integrity_errors.is_empty() && self.foreign_key_violations == 0
    }

    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.integrity_errors.is_empty() {
            parts.push(format!(
                "integrity_check: {}",
                self.integrity_errors.join(" | ")
            ));
        }
        if self.foreign_key_violations > 0 {
            parts.push(format!(
                "{} foreign key violation(s), e.g. {}",
                self.foreign_key_violations,
                self.foreign_key_samples.join(", ")
            ));
        }
        if parts.is_empty() {
            "ok".into()
        } else {
            parts.join("; ")
        }
    }
}

/// Run `PRAGMA integrity_check` and `PRAGMA foreign_key_check`.
pub(crate) async fn check_database(pool: &SqlitePool) -> BackupResult<DatabaseCheck> {
    let mut check = DatabaseCheck::default();
    let rows = sqlx::query("PRAGMA integrity_check")
        .fetch_all(pool)
        .await?;
    for row in rows {
        let message: String = row.try_get(0)?;
        if message != "ok" {
            check.integrity_errors.push(message);
        }
    }
    let rows = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(pool)
        .await?;
    check.foreign_key_violations = rows.len() as u64;
    for row in rows.iter().take(5) {
        let table: String = row.try_get(0)?;
        let parent: String = row.try_get(2)?;
        check
            .foreign_key_samples
            .push(format!("{table} -> {parent}"));
    }
    Ok(check)
}

/// An ordinary user table and its columns.
#[derive(Debug, Clone)]
pub(crate) struct TableInfo {
    pub name: String,
    pub columns: Vec<String>,
}

/// Ordinary tables of the database (no SQLite internals, no virtual tables
/// and none of their shadow tables), with their column names.
pub(crate) async fn list_tables(pool: &SqlitePool) -> BackupResult<Vec<TableInfo>> {
    let rows =
        sqlx::query("SELECT name, sql FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .fetch_all(pool)
            .await?;
    let mut virtual_tables = Vec::new();
    let mut ordinary = Vec::new();
    for row in rows {
        let name: String = row.try_get("name")?;
        let sql: Option<String> = row.try_get("sql")?;
        if name.starts_with("sqlite_") {
            continue;
        }
        if sql.as_deref().is_some_and(|s| {
            s.trim_start()
                .to_ascii_uppercase()
                .starts_with("CREATE VIRTUAL")
        }) {
            virtual_tables.push(name);
        } else {
            ordinary.push(name);
        }
    }
    let mut out = Vec::new();
    for name in ordinary {
        if virtual_tables.iter().any(|v| {
            name.strip_prefix(v.as_str())
                .is_some_and(|rest| rest.starts_with('_'))
        }) {
            continue;
        }
        let columns = table_columns(pool, &name).await?;
        out.push(TableInfo { name, columns });
    }
    Ok(out)
}

pub(crate) async fn table_columns(pool: &SqlitePool, table: &str) -> BackupResult<Vec<String>> {
    let rows = sqlx::query("SELECT name FROM pragma_table_info(?1) ORDER BY cid")
        .bind(table)
        .fetch_all(pool)
        .await?;
    rows.iter()
        .map(|r| r.try_get::<String, _>(0).map_err(BackupError::from))
        .collect()
}

/// Quote an identifier for use in dynamically built SQL.
pub(crate) fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Rows per ordinary table.
pub(crate) async fn row_counts(pool: &SqlitePool) -> BackupResult<BTreeMap<String, i64>> {
    let mut out = BTreeMap::new();
    for table in list_tables(pool).await? {
        let sql = format!("SELECT COUNT(*) FROM {}", quote_ident(&table.name));
        let (n,): (i64,) = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .fetch_one(pool)
            .await?;
        out.insert(table.name, n);
    }
    Ok(out)
}

/// Fold the write-ahead log into the main file and leave a single-file
/// database behind, then close the pool. Used on staged databases, which
/// must be movable as one file.
pub(crate) async fn checkpoint_and_close(pool: SqlitePool, path: &Path) -> BackupResult<()> {
    let row = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .fetch_one(&pool)
        .await?;
    let busy: i64 = row.try_get(0)?;
    pool.close().await;
    if busy != 0 {
        return Err(BackupError::Internal(format!(
            "could not checkpoint {}",
            path.display()
        )));
    }
    for suffix in ["-wal", "-shm"] {
        let side = crate::fsutil::sibling_with_suffix(path, suffix);
        match std::fs::metadata(&side) {
            Ok(meta) if suffix == "-wal" && meta.len() > 0 => {
                return Err(BackupError::Internal(format!(
                    "{} still has content after checkpoint",
                    side.display()
                )));
            }
            Ok(_) => crate::fsutil::remove_file_if_exists(&side)
                .map_err(|e| BackupError::io_at("remove", &side, e))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(BackupError::io_at("inspect", &side, e)),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn snapshot_is_a_standalone_readable_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = aai_storage::Db::open(&dir.path().join("live.db"))
            .await
            .unwrap();
        db.settings().set("k", &"v").await.unwrap();
        let copy = dir.path().join("copy.db");
        snapshot_into(db.pool(), &copy).await.unwrap();

        let before: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let ro = open_read_only(&copy).await.unwrap();
        assert!(check_database(&ro).await.unwrap().is_ok());
        let (v,): (String,) = sqlx::query_as("SELECT value FROM settings WHERE key = 'k'")
            .fetch_one(&ro)
            .await
            .unwrap();
        assert_eq!(v, "\"v\"");
        assert!(
            sqlx::query("DELETE FROM settings")
                .execute(&ro)
                .await
                .is_err(),
            "the copy must be opened read-only"
        );
        ro.close().await;
        let mut after: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let mut before = before;
        before.sort();
        after.sort();
        assert_eq!(
            before, after,
            "opening a copy read-only must not create any file next to it"
        );

        assert!(
            snapshot_into(db.pool(), &copy).await.is_err(),
            "an existing target is never overwritten"
        );
        db.close().await;
    }

    #[tokio::test]
    async fn foreign_key_violations_are_reported() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .in_memory(true)
                    .foreign_keys(false),
            )
            .await
            .unwrap();
        sqlx::query("CREATE TABLE p (id INTEGER PRIMARY KEY)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE c (id INTEGER PRIMARY KEY, p INTEGER REFERENCES p(id))")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO c (id, p) VALUES (1, 99)")
            .execute(&pool)
            .await
            .unwrap();
        let check = check_database(&pool).await.unwrap();
        assert!(!check.is_ok());
        assert_eq!(check.foreign_key_violations, 1);
        assert!(check.describe().contains("c -> p"));
    }

    #[tokio::test]
    async fn tables_exclude_fts_shadow_tables() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let names: Vec<String> = list_tables(db.pool())
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect();
        assert!(names.contains(&"companies".to_string()));
        assert!(names.contains(&"memories".to_string()));
        assert!(
            !names.iter().any(|n| n.starts_with("memories_fts")),
            "{names:?}"
        );
        let counts = row_counts(db.pool()).await.unwrap();
        assert_eq!(counts.get("companies"), Some(&0));
    }
}
