//! Reading, marking and dismissing stored notifications.

use super::*;

impl NotificationService {
    pub async fn get(&self, id: NotificationId) -> CommsResult<Notification> {
        let sql = format!("SELECT {COLS} FROM notifications WHERE id = ?");
        let row = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id.to_string())
            .fetch_optional(self.pool())
            .await?;
        row.as_ref()
            .map(notification_from_row)
            .transpose()?
            .ok_or_else(|| CommsError::not_found("notification", id))
    }

    /// Notifications matching the filter: unread first, then newest first.
    pub async fn list(&self, filter: &NotificationFilter) -> CommsResult<Vec<Notification>> {
        // Built from constant fragments; every value is bound.
        let mut sql = format!("SELECT {COLS} FROM notifications WHERE 1 = 1");
        let mut binds: Vec<String> = Vec::new();
        if filter.unread_only {
            sql.push_str(" AND read_at IS NULL");
        }
        if !filter.include_dismissed {
            sql.push_str(" AND dismissed_at IS NULL");
        }
        if !filter.kinds.is_empty() {
            sql.push_str(" AND kind IN (");
            sql.push_str(&vec!["?"; filter.kinds.len()].join(", "));
            sql.push(')');
            binds.extend(filter.kinds.iter().map(|k| k.as_str().to_string()));
        }
        let entity_filters: [(&'static str, Option<String>); 5] = [
            (" AND task_id = ?", filter.task.map(|x| x.to_string())),
            (" AND project_id = ?", filter.project.map(|x| x.to_string())),
            (
                " AND employee_id = ?",
                filter.employee.map(|x| x.to_string()),
            ),
            (" AND company_id = ?", filter.company.map(|x| x.to_string())),
            (" AND account_id = ?", filter.account.map(|x| x.to_string())),
        ];
        for (clause, value) in entity_filters {
            if let Some(value) = value {
                sql.push_str(clause);
                binds.push(value);
            }
        }
        if filter.min_severity.is_some() {
            sql.push_str(" AND severity >= ?");
        }
        // Strictly after the cursor in the ORDER BY below. Written so the
        // listing index can seek: within the cursor's read/unread group the
        // range starts at its `created_at`; after an unread cursor every read
        // notification follows too.
        match filter.after.map(|c| c.read) {
            None => {}
            Some(true) => sql.push_str(KEYSET_IN_READ),
            Some(false) => sql.push_str(KEYSET_IN_UNREAD),
        }
        // After a read cursor every row is read, so the first key is
        // constant; leaving it out lets SQLite see that the listing index
        // already delivers the order (it does not match the expression).
        sql.push_str(if filter.after.is_some_and(|c| c.read) {
            " ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?"
        } else {
            " ORDER BY (read_at IS NOT NULL), created_at DESC, id DESC LIMIT ? OFFSET ?"
        });

        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for value in binds {
            q = q.bind(value);
        }
        if let Some(min) = filter.min_severity {
            q = q.bind(min.rank());
        }
        if let Some(c) = &filter.after {
            let at = ts(c.created_at);
            q = q.bind(at.clone()).bind(at).bind(c.id.to_string());
        }
        let limit = if filter.limit == 0 {
            50
        } else {
            filter.limit.min(500)
        };
        let rows = q
            .bind(i64::from(limit))
            .bind(i64::from(filter.offset))
            .fetch_all(self.pool())
            .await?;
        rows.iter().map(notification_from_row).collect()
    }

    /// Notifications that are neither read nor dismissed.
    pub async fn unread_count(&self) -> CommsResult<u64> {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM notifications WHERE read_at IS NULL AND dismissed_at IS NULL",
        )
        .fetch_one(self.pool())
        .await?;
        Ok(count_u64(n))
    }

    /// Mark one notification read. Reading twice keeps the first timestamp.
    pub async fn mark_read(&self, id: NotificationId) -> CommsResult<Notification> {
        self.stamp(
            "UPDATE notifications SET read_at = COALESCE(read_at, ?) WHERE id = ?",
            id,
        )
        .await
    }

    /// Mark every unread, undismissed notification read; returns how many changed.
    pub async fn mark_all_read(&self) -> CommsResult<u64> {
        let r = sqlx::query(
            "UPDATE notifications SET read_at = ? WHERE read_at IS NULL AND dismissed_at IS NULL",
        )
        .bind(ts((self.inner.clock)()))
        .execute(self.pool())
        .await?;
        Ok(r.rows_affected())
    }

    /// Hide a notification from the default list. It no longer counts as unread.
    pub async fn dismiss(&self, id: NotificationId) -> CommsResult<Notification> {
        self.stamp(
            "UPDATE notifications SET dismissed_at = COALESCE(dismissed_at, ?) WHERE id = ?",
            id,
        )
        .await
    }

    pub(super) async fn stamp(
        &self,
        sql: &'static str,
        id: NotificationId,
    ) -> CommsResult<Notification> {
        let r = sqlx::query(sql)
            .bind(ts((self.inner.clock)()))
            .bind(id.to_string())
            .execute(self.pool())
            .await?;
        if r.rows_affected() == 0 {
            return Err(CommsError::not_found("notification", id));
        }
        self.get(id).await
    }
}

pub(super) fn notification_from_row(r: &SqliteRow) -> CommsResult<Notification> {
    fn opt_id<T: std::str::FromStr>(r: &SqliteRow, column: &'static str) -> CommsResult<Option<T>> {
        let raw: Option<String> = r.get(column);
        raw.as_deref().map(|v| parse_id(column, v)).transpose()
    }
    let id: String = r.get("id");
    let kind: String = r.get("kind");
    let severity: i64 = r.get("severity");
    Ok(Notification {
        id: parse_id("notification id", &id)?,
        kind: NotificationKind::parse(&kind)
            .ok_or_else(|| CommsError::corrupt(format!("notification kind {kind:?}")))?,
        severity: Severity::from_rank(severity)
            .ok_or_else(|| CommsError::corrupt(format!("notification severity {severity}")))?,
        title: r.get("title"),
        body: r.get("body"),
        entities: EntityRefs {
            task: opt_id(r, "task_id")?,
            project: opt_id(r, "project_id")?,
            employee: opt_id(r, "employee_id")?,
            company: opt_id(r, "company_id")?,
            account: opt_id(r, "account_id")?,
        },
        created_at: parse_ts(r.get("created_at"))?,
        read_at: parse_opt_ts(r.get("read_at"))?,
        dismissed_at: parse_opt_ts(r.get("dismissed_at"))?,
    })
}
