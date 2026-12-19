//! Skills, assignments and usage queries.

use super::*;

impl Store {
    // ---- skills ---------------------------------------------------------

    pub async fn insert_skill(&self, s: &SkillInfo) -> Result<()> {
        sqlx::query(
            "INSERT INTO skills (package_id, version, name, description, rel_dir, license, compatibility, metadata, allowed_tools, body_tokens)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&s.skill.package_id)
        .bind(&s.version)
        .bind(&s.skill.name)
        .bind(&s.description)
        .bind(&s.rel_dir)
        .bind(&s.license)
        .bind(&s.compatibility)
        .bind(serde_json::to_string(&s.metadata)?)
        .bind(serde_json::to_string(&s.allowed_tools)?)
        .bind(i64::try_from(s.body_tokens).unwrap_or(i64::MAX))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn skills_of_version(
        &self,
        package_id: &str,
        version: &str,
    ) -> Result<Vec<SkillInfo>> {
        let rows =
            sqlx::query("SELECT * FROM skills WHERE package_id = ? AND version = ? ORDER BY name")
                .bind(package_id)
                .bind(version)
                .fetch_all(&self.pool)
                .await?;
        rows.iter().map(skill_from_row).collect()
    }

    /// Skills of approved, active versions of enabled packages that the
    /// curator has not archived: the only skills an agent can ever see.
    pub async fn visible_skills(&self) -> Result<Vec<SkillInfo>> {
        let rows = sqlx::query(
            "SELECT s.* FROM skills s
             JOIN skill_packages p ON p.id = s.package_id AND p.active_version = s.version AND p.enabled = 1
             JOIN skill_package_versions v ON v.package_id = s.package_id AND v.version = s.version AND v.state = 'approved'
             LEFT JOIN skill_lifecycle l ON l.package_id = s.package_id AND l.skill_name = s.name
             WHERE l.state IS NULL OR l.state <> 'archived'
             ORDER BY s.name, s.package_id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(skill_from_row).collect()
    }

    // ---- assignments ----------------------------------------------------

    pub async fn upsert_assignment(
        &self,
        skill: &SkillRef,
        scope: &Scope,
        enabled: bool,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_assignments (package_id, skill_name, scope_kind, scope_id, enabled, updated_at) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(package_id, skill_name, scope_kind, scope_id) DO UPDATE SET enabled = excluded.enabled, updated_at = excluded.updated_at",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .bind(scope.kind())
        .bind(scope.id())
        .bind(enabled)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Insert an assignment only when none exists for that skill and scope. Returns whether it was inserted.
    pub async fn insert_assignment_if_absent(
        &self,
        skill: &SkillRef,
        scope: &Scope,
        enabled: bool,
    ) -> Result<bool> {
        let r = sqlx::query(
            "INSERT INTO skill_assignments (package_id, skill_name, scope_kind, scope_id, enabled, updated_at) VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(package_id, skill_name, scope_kind, scope_id) DO NOTHING",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .bind(scope.kind())
        .bind(scope.id())
        .bind(enabled)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected() > 0)
    }

    pub async fn delete_assignment(&self, skill: &SkillRef, scope: &Scope) -> Result<bool> {
        let r = sqlx::query("DELETE FROM skill_assignments WHERE package_id = ? AND skill_name = ? AND scope_kind = ? AND scope_id = ?")
            .bind(&skill.package_id)
            .bind(&skill.name)
            .bind(scope.kind())
            .bind(scope.id())
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected() > 0)
    }

    /// Every assignment, optionally restricted to one package.
    pub async fn assignments(&self, package_id: Option<&str>) -> Result<Vec<Assignment>> {
        let rows = match package_id {
            Some(id) => {
                sqlx::query("SELECT * FROM skill_assignments WHERE package_id = ? ORDER BY skill_name, scope_kind, scope_id")
                    .bind(id)
                    .fetch_all(&self.pool)
                    .await?
            }
            None => {
                sqlx::query("SELECT * FROM skill_assignments ORDER BY package_id, skill_name, scope_kind, scope_id")
                    .fetch_all(&self.pool)
                    .await?
            }
        };
        rows.iter()
            .map(|r| {
                let kind: String = r.get("scope_kind");
                Ok(Assignment {
                    skill: SkillRef {
                        package_id: r.get("package_id"),
                        name: r.get("skill_name"),
                    },
                    scope: Scope::from_parts(&kind, r.get("scope_id"))
                        .ok_or_else(|| corrupt("scope kind", &kind))?,
                    enabled: r.get("enabled"),
                    updated_at: parse_ts(r.get("updated_at"))?,
                })
            })
            .collect()
    }

    // ---- usage ----------------------------------------------------------

    pub async fn record_usage(&self, skill: &SkillRef, caller: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO skill_usage (package_id, skill_name, caller_id, load_count, last_used_at) VALUES (?, ?, ?, 1, ?)
             ON CONFLICT(package_id, skill_name, caller_id) DO UPDATE SET load_count = load_count + 1, last_used_at = excluded.last_used_at",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .bind(caller)
        .bind(ts(aai_core::now()))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn usage(&self, skill: &SkillRef) -> Result<SkillUsage> {
        let rows = sqlx::query(
            "SELECT caller_id, load_count, last_used_at FROM skill_usage WHERE package_id = ? AND skill_name = ? ORDER BY last_used_at DESC, caller_id",
        )
        .bind(&skill.package_id)
        .bind(&skill.name)
        .fetch_all(&self.pool)
        .await?;
        let mut usage = SkillUsage::default();
        for r in &rows {
            let count: i64 = r.get("load_count");
            let at = parse_ts(r.get("last_used_at"))?;
            usage.times_loaded += count.max(0) as u64;
            usage.last_used_at = Some(usage.last_used_at.map_or(at, |cur| cur.max(at)));
            usage.by_caller.push(CallerUsage {
                caller_id: r.get("caller_id"),
                times_loaded: count.max(0) as u64,
                last_used_at: at,
            });
        }
        Ok(usage)
    }
}
