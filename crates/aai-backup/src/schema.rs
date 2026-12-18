//! Schema versions: what the running build expects, what a database has
//! applied, and whether one can become the other.

use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::BTreeMap;

use crate::error::{BackupError, BackupResult};
use crate::fsutil::hex;
use crate::manifest::MigrationRecord;

/// The same migration set `aai-storage` embeds, read from the same directory
/// at compile time. A test asserts that it produces exactly the schema
/// `aai_storage::Db::open` produces.
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../aai-storage/migrations");

/// The migrations of the running build, ascending.
pub fn build_migrations() -> Vec<MigrationRecord> {
    let mut list: Vec<MigrationRecord> = MIGRATOR
        .iter()
        .filter(|m| !m.migration_type.is_down_migration())
        .map(|m| MigrationRecord {
            version: m.version,
            description: m.description.to_string(),
            checksum: hex(&m.checksum),
        })
        .collect();
    list.sort_by_key(|m| m.version);
    list
}

/// How a database's schema relates to the running build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SchemaCompatibility {
    /// Exactly the migrations of this build.
    Same,
    /// A subset of this build's migrations: restorable, `pending` will be applied.
    OlderMigratable { pending: Vec<i64> },
    /// Contains migrations this build does not know. Never restored.
    NewerThanApp { unknown: Vec<i64> },
    /// Cannot be brought to this build's schema (changed or failed migration).
    Incompatible { reason: String },
}

impl SchemaCompatibility {
    pub fn is_restorable(&self) -> bool {
        matches!(self, Self::Same | Self::OlderMigratable { .. })
    }

    /// `Ok` when restorable, otherwise the error a restore must fail with.
    pub fn require_restorable(&self) -> BackupResult<()> {
        match self {
            Self::Same | Self::OlderMigratable { .. } => Ok(()),
            Self::NewerThanApp { unknown } => Err(BackupError::NewerSchema {
                unknown: unknown.clone(),
            }),
            Self::Incompatible { reason } => Err(BackupError::IncompatibleSchema(reason.clone())),
        }
    }
}

/// Compare a database's applied migrations with a build's migration list.
pub fn compare_schema(
    applied: &[MigrationRecord],
    build: &[MigrationRecord],
) -> SchemaCompatibility {
    let known: BTreeMap<i64, &MigrationRecord> = build.iter().map(|m| (m.version, m)).collect();
    let unknown: Vec<i64> = applied
        .iter()
        .filter(|m| !known.contains_key(&m.version))
        .map(|m| m.version)
        .collect();
    if !unknown.is_empty() {
        return SchemaCompatibility::NewerThanApp { unknown };
    }
    for m in applied {
        if let Some(expected) = known.get(&m.version)
            && expected.checksum != m.checksum
        {
            return SchemaCompatibility::Incompatible {
                reason: format!(
                    "migration {} ({}) differs from the one in this build",
                    m.version, m.description
                ),
            };
        }
    }
    let have: std::collections::BTreeSet<i64> = applied.iter().map(|m| m.version).collect();
    let pending: Vec<i64> = build
        .iter()
        .map(|m| m.version)
        .filter(|v| !have.contains(v))
        .collect();
    if pending.is_empty() {
        SchemaCompatibility::Same
    } else {
        SchemaCompatibility::OlderMigratable { pending }
    }
}

/// Compare with the running build.
pub fn compatibility_with_build(applied: &[MigrationRecord]) -> SchemaCompatibility {
    compare_schema(applied, &build_migrations())
}

/// Applied migrations of a database, ascending. A database without a
/// migrations table has none. A migration recorded as failed is an error:
/// such a database is neither backed up nor restored as if it were healthy.
pub(crate) async fn applied_migrations(pool: &SqlitePool) -> BackupResult<Vec<MigrationRecord>> {
    let has_table: Option<(String,)> = sqlx::query_as(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name = '_sqlx_migrations'",
    )
    .fetch_optional(pool)
    .await?;
    if has_table.is_none() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(
        "SELECT version, description, success, checksum FROM _sqlx_migrations ORDER BY version",
    )
    .fetch_all(pool)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let version: i64 = row.try_get("version")?;
        let success: bool = row.try_get("success")?;
        if !success {
            return Err(BackupError::IncompatibleSchema(format!(
                "migration {version} is recorded as failed"
            )));
        }
        let checksum: Vec<u8> = row.try_get("checksum")?;
        out.push(MigrationRecord {
            version,
            description: row.try_get("description")?,
            checksum: hex(&checksum),
        });
    }
    Ok(out)
}

/// Apply this build's pending migrations.
pub(crate) async fn migrate_forward(pool: &SqlitePool) -> BackupResult<()> {
    MIGRATOR
        .run(pool)
        .await
        .map_err(|e| BackupError::MigrationFailed(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(version: i64, checksum: &str) -> MigrationRecord {
        MigrationRecord {
            version,
            description: format!("m{version}"),
            checksum: checksum.into(),
        }
    }

    #[test]
    fn compares_applied_with_build() {
        let build = vec![rec(1, "a"), rec(2, "b"), rec(3, "c")];
        assert_eq!(compare_schema(&build, &build), SchemaCompatibility::Same);
        assert_eq!(
            compare_schema(&build[..1], &build),
            SchemaCompatibility::OlderMigratable {
                pending: vec![2, 3]
            }
        );
        assert_eq!(
            compare_schema(&[rec(1, "a"), rec(3, "c")], &build),
            SchemaCompatibility::OlderMigratable { pending: vec![2] }
        );
        assert_eq!(
            compare_schema(&[], &build),
            SchemaCompatibility::OlderMigratable {
                pending: vec![1, 2, 3]
            }
        );
        assert_eq!(
            compare_schema(
                &[rec(1, "a"), rec(2, "b"), rec(3, "c"), rec(9, "z")],
                &build
            ),
            SchemaCompatibility::NewerThanApp { unknown: vec![9] }
        );
        assert!(matches!(
            compare_schema(&[rec(1, "a"), rec(2, "CHANGED")], &build),
            SchemaCompatibility::Incompatible { .. }
        ));
    }

    #[test]
    fn only_same_and_older_are_restorable() {
        assert!(SchemaCompatibility::Same.require_restorable().is_ok());
        assert!(
            SchemaCompatibility::OlderMigratable { pending: vec![2] }
                .require_restorable()
                .is_ok()
        );
        assert!(matches!(
            SchemaCompatibility::NewerThanApp { unknown: vec![9] }.require_restorable(),
            Err(BackupError::NewerSchema { unknown }) if unknown == vec![9]
        ));
        assert!(matches!(
            SchemaCompatibility::Incompatible { reason: "x".into() }.require_restorable(),
            Err(BackupError::IncompatibleSchema(_))
        ));
    }

    #[tokio::test]
    async fn embedded_migrations_match_the_storage_crate() {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let applied = applied_migrations(db.pool()).await.unwrap();
        assert!(!applied.is_empty());
        assert_eq!(
            applied,
            build_migrations(),
            "aai-backup and aai-storage must embed the same migrations"
        );
        assert_eq!(
            compatibility_with_build(&applied),
            SchemaCompatibility::Same
        );
    }

    #[tokio::test]
    async fn a_database_without_a_migrations_table_has_no_applied_migrations() {
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        assert!(applied_migrations(&pool).await.unwrap().is_empty());
    }
}
