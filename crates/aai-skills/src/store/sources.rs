//! Sources, listings, trusted publishers and the audit log.

use super::*;

impl Store {
    // ---- sources --------------------------------------------------------

    pub async fn insert_source(&self, s: &Source) -> Result<()> {
        sqlx::query("INSERT INTO skill_sources (id, name, kind, location, enabled, created_at) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(s.id.to_string())
            .bind(&s.name)
            .bind(s.kind.as_str())
            .bind(&s.location)
            .bind(s.enabled)
            .bind(ts(s.created_at))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn source(&self, id: SourceId) -> Result<Option<Source>> {
        let row = sqlx::query("SELECT * FROM skill_sources WHERE id = ?")
            .bind(id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.as_ref().map(source_from_row).transpose()
    }

    pub async fn sources(&self) -> Result<Vec<Source>> {
        let rows = sqlx::query("SELECT * FROM skill_sources ORDER BY created_at, id")
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(source_from_row).collect()
    }

    pub async fn set_source_enabled(&self, id: SourceId, enabled: bool) -> Result<bool> {
        let r = sqlx::query("UPDATE skill_sources SET enabled = ? WHERE id = ?")
            .bind(enabled)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete_source(&self, id: SourceId) -> Result<bool> {
        let r = sqlx::query("DELETE FROM skill_sources WHERE id = ?")
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn set_source_result(&self, id: SourceId, error: Option<&str>) -> Result<()> {
        sqlx::query("UPDATE skill_sources SET last_refreshed_at = ?, last_error = ? WHERE id = ?")
            .bind(ts(aai_core::now()))
            .bind(error)
            .bind(id.to_string())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Replace what a source is known to offer.
    pub async fn replace_listings(
        &self,
        id: SourceId,
        listings: &[AvailablePackage],
    ) -> Result<()> {
        let mut tx = aai_storage::begin_write(&self.pool).await?;
        sqlx::query("DELETE FROM skill_source_packages WHERE source_id = ?")
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        let now = ts(aai_core::now());
        for l in listings {
            sqlx::query(
                "INSERT INTO skill_source_packages (source_id, package_id, version, listing, seen_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(source_id, package_id, version) DO UPDATE SET listing = excluded.listing, seen_at = excluded.seen_at",
            )
            .bind(id.to_string())
            .bind(&l.package_id)
            .bind(&l.version)
            .bind(serde_json::to_string(l)?)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Listings of one source, or of every source.
    pub async fn listings(&self, source: Option<SourceId>) -> Result<Vec<AvailablePackage>> {
        let rows = match source {
            Some(id) => {
                sqlx::query("SELECT listing FROM skill_source_packages WHERE source_id = ? ORDER BY package_id, version")
                    .bind(id.to_string())
                    .fetch_all(&self.pool)
                    .await?
            }
            None => sqlx::query("SELECT listing FROM skill_source_packages ORDER BY package_id, version").fetch_all(&self.pool).await?,
        };
        rows.iter()
            .map(|r| Ok(serde_json::from_str(r.get("listing"))?))
            .collect()
    }

    /// Versions of one package that any source currently lists.
    pub async fn listed_versions(&self, package_id: &str) -> Result<Vec<String>> {
        let rows = sqlx::query(
            "SELECT l.version FROM skill_source_packages l JOIN skill_sources s ON s.id = l.source_id AND s.enabled = 1 WHERE l.package_id = ?",
        )
        .bind(package_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows.iter().map(|r| r.get("version")).collect())
    }

    // ---- trusted publishers --------------------------------------------

    pub async fn upsert_publisher(&self, public_key: &str, name: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_trusted_publishers (public_key, name, added_at) VALUES (?, ?, ?)
             ON CONFLICT(public_key) DO UPDATE SET name = excluded.name",
        )
        .bind(public_key)
        .bind(name)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn delete_publisher(&self, public_key: &str) -> Result<bool> {
        let r = sqlx::query("DELETE FROM skill_trusted_publishers WHERE public_key = ?")
            .bind(public_key)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn publishers(&self) -> Result<Vec<TrustedPublisher>> {
        let rows = sqlx::query("SELECT public_key, name, added_at FROM skill_trusted_publishers ORDER BY name, public_key")
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|r| {
                Ok(TrustedPublisher {
                    public_key: r.get("public_key"),
                    name: r.get("name"),
                    added_at: parse_ts(r.get("added_at"))?,
                })
            })
            .collect()
    }

    // ---- audit ----------------------------------------------------------

    pub async fn insert_audit(&self, e: &AuditEntry) -> Result<()> {
        sqlx::query("INSERT INTO skill_audit (id, at, action, package_id, version, detail) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(&e.id)
            .bind(ts(e.at))
            .bind(&e.action)
            .bind(&e.package_id)
            .bind(&e.version)
            .bind(serde_json::to_string(&e.detail)?)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Most recent audit entries first, optionally for one package.
    pub async fn audit(&self, package_id: Option<&str>, limit: i64) -> Result<Vec<AuditEntry>> {
        let limit = limit.clamp(1, 1000);
        let rows = match package_id {
            Some(id) => sqlx::query(
                "SELECT * FROM skill_audit WHERE package_id = ? ORDER BY at DESC, id DESC LIMIT ?",
            )
            .bind(id)
            .bind(limit)
            .fetch_all(&self.pool)
            .await?,
            None => {
                sqlx::query("SELECT * FROM skill_audit ORDER BY at DESC, id DESC LIMIT ?")
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?
            }
        };
        rows.iter()
            .map(|r| {
                Ok(AuditEntry {
                    id: r.get("id"),
                    at: parse_ts(r.get("at"))?,
                    action: r.get("action"),
                    package_id: r.get("package_id"),
                    version: r.get("version"),
                    detail: serde_json::from_str(r.get("detail"))?,
                })
            })
            .collect()
    }
}
