//! [`NotificationService`]: raising, storing and reading owner notifications.

use super::mapping::notification_for_event;
use super::model::{
    EntityRefs, NewNotification, Notification, NotificationFilter, NotificationId,
    NotificationKind, Severity,
};
use super::preferences::NotificationPreferences;
use crate::error::{CommsError, CommsResult};
use crate::service::{Clock, count_u64, parse_id, parse_opt_ts};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::{Db, parse_ts, ts};
use chrono::Duration;
use sqlx::Row;
use sqlx::sqlite::SqliteRow;
use std::sync::Arc;
use tokio::sync::broadcast;

/// Settings key under which [`NotificationPreferences`] are persisted.
pub const PREFERENCES_KEY: &str = "notifications.preferences";

/// Keyset condition after a read cursor: `created_at`, `created_at`, `id`.
const KEYSET_IN_READ: &str = " AND (read_at IS NOT NULL) = 1 \
     AND created_at <= ? AND (created_at < ? OR id < ?)";
/// Keyset condition after an unread cursor: `created_at`, `created_at`, `id`.
const KEYSET_IN_UNREAD: &str = " AND (((read_at IS NOT NULL) = 0 \
     AND created_at <= ? AND (created_at < ? OR id < ?)) OR (read_at IS NOT NULL) = 1)";

const COLS: &str = "id, kind, severity, title, body, task_id, project_id, employee_id, company_id, account_id, created_at, read_at, dismissed_at";
const MAX_TITLE_CHARS: usize = 200;
const MAX_BODY_CHARS: usize = 4000;

/// A notification that was recorded, and whether the desktop app should toast it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub notification: Notification,
    pub toast: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuppressReason {
    /// The user disabled this kind.
    KindDisabled,
    /// Below the global or per-kind minimum severity.
    BelowMinimumSeverity { minimum: Severity },
    /// The same condition was already reported inside the de-duplication window.
    Duplicate { existing: NotificationId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyOutcome {
    Delivered(Delivery),
    /// Nothing was recorded, by the user's preferences or by de-duplication.
    Suppressed(SuppressReason),
}

impl NotifyOutcome {
    pub fn delivered(&self) -> Option<&Delivery> {
        match self {
            Self::Delivered(d) => Some(d),
            Self::Suppressed(_) => None,
        }
    }
}

#[derive(Clone)]
pub struct NotificationService {
    inner: Arc<Inner>,
}

struct Inner {
    db: Db,
    bus: EventBus,
    clock: Clock,
    /// Serialises the de-duplication check with the insert.
    write_lock: tokio::sync::Mutex<()>,
    live: broadcast::Sender<Delivery>,
}

impl NotificationService {
    pub fn new(db: Db, bus: EventBus) -> Self {
        Self::with_clock(db, bus, Arc::new(aai_core::now))
    }

    /// Like [`Self::new`] with an injected clock (quiet hours and de-duplication depend on time).
    pub fn with_clock(db: Db, bus: EventBus, clock: Clock) -> Self {
        let (live, _) = broadcast::channel(256);
        Self {
            inner: Arc::new(Inner {
                db,
                bus,
                clock,
                write_lock: tokio::sync::Mutex::new(()),
                live,
            }),
        }
    }

    /// Live feed of recorded notifications, for the desktop app to display and toast.
    pub fn subscribe(&self) -> broadcast::Receiver<Delivery> {
        self.inner.live.subscribe()
    }

    // ---- preferences ----------------------------------------------------

    /// The stored preferences, or the defaults if the user never changed them.
    pub async fn preferences(&self) -> CommsResult<NotificationPreferences> {
        Ok(self
            .inner
            .db
            .settings()
            .get(PREFERENCES_KEY)
            .await?
            .unwrap_or_default())
    }

    pub async fn set_preferences(&self, preferences: &NotificationPreferences) -> CommsResult<()> {
        if let Some(q) = preferences.quiet_hours
            && !(-1440..=1440).contains(&q.utc_offset_minutes)
        {
            return Err(CommsError::invalid(
                "quiet hours UTC offset must be within a day",
            ));
        }
        self.inner
            .db
            .settings()
            .set(PREFERENCES_KEY, preferences)
            .await?;
        self.inner.bus.publish(Event::new(
            EventKind::SettingsChanged,
            "Notification preferences updated",
            serde_json::json!({"key": PREFERENCES_KEY}),
        ));
        Ok(())
    }

    // ---- raising --------------------------------------------------------

    /// Raise a notification, subject to the user's preferences.
    ///
    /// Suppression is an expected outcome, not an error: the result says
    /// whether the notification was recorded and, if so, whether to toast it.
    pub async fn notify(&self, new: NewNotification) -> CommsResult<NotifyOutcome> {
        let title: String = new.title.trim().chars().take(MAX_TITLE_CHARS).collect();
        if title.is_empty() {
            return Err(CommsError::invalid("a notification needs a title"));
        }
        let body: String = new.body.trim().chars().take(MAX_BODY_CHARS).collect();
        let new = NewNotification { title, body, ..new };

        let prefs = self.preferences().await?;
        if !prefs.for_kind(new.kind).enabled {
            return Ok(NotifyOutcome::Suppressed(SuppressReason::KindDisabled));
        }
        let minimum = prefs.effective_min_severity(new.kind);
        if new.severity < minimum {
            return Ok(NotifyOutcome::Suppressed(
                SuppressReason::BelowMinimumSeverity { minimum },
            ));
        }

        let now = (self.inner.clock)();
        let key = new.effective_dedupe_key();
        let id = NotificationId::new();
        {
            let _guard = self.inner.write_lock.lock().await;
            if prefs.dedupe_window_secs > 0 {
                let window = Duration::seconds(
                    i64::try_from(prefs.dedupe_window_secs)
                        .unwrap_or(i64::MAX)
                        .min(315_360_000),
                );
                let existing: Option<(String,)> =
                    sqlx::query_as("SELECT id FROM notifications WHERE dedupe_key = ? AND created_at > ? ORDER BY created_at DESC LIMIT 1")
                        .bind(&key)
                        .bind(ts(now - window))
                        .fetch_optional(self.pool())
                        .await?;
                if let Some((existing,)) = existing {
                    return Ok(NotifyOutcome::Suppressed(SuppressReason::Duplicate {
                        existing: parse_id("notification id", &existing)?,
                    }));
                }
            }
            sqlx::query(
                "INSERT INTO notifications (id, kind, severity, title, body, task_id, project_id, employee_id, company_id, account_id, dedupe_key, created_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(id.to_string())
            .bind(new.kind.as_str())
            .bind(new.severity.rank())
            .bind(&new.title)
            .bind(&new.body)
            .bind(new.entities.task.map(|x| x.to_string()))
            .bind(new.entities.project.map(|x| x.to_string()))
            .bind(new.entities.employee.map(|x| x.to_string()))
            .bind(new.entities.company.map(|x| x.to_string()))
            .bind(new.entities.account.map(|x| x.to_string()))
            .bind(&key)
            .bind(ts(now))
            .execute(self.pool())
            .await?;
        }
        let delivery = Delivery {
            notification: self.get(id).await?,
            toast: prefs.should_toast(new.kind, new.severity, now),
        };
        // Having no live subscribers is normal.
        let _ = self.inner.live.send(delivery.clone());
        self.inner.bus.publish(created_event(&delivery));
        Ok(NotifyOutcome::Delivered(delivery))
    }

    /// Translate a bus event with [`notification_for_event`] and raise the
    /// result. `None` when the event is not something the user is told about.
    ///
    /// Publishers usually put only the employee's id in the payload; the name
    /// is looked up in the shared `employees` table so the notification can
    /// say who (`employee_name`, unless the payload already has a name).
    pub async fn notify_event(&self, event: &Event) -> CommsResult<Option<NotifyOutcome>> {
        let Some(new) = notification_for_event(event) else {
            return Ok(None);
        };
        let new = match self.with_employee_name(event).await? {
            Some(named) => notification_for_event(&named).unwrap_or(new),
            None => new,
        };
        Ok(Some(self.notify(new).await?))
    }

    /// A copy of `event` with `employee_name` filled in from the `employees`
    /// table, or `None` when there is nothing to add.
    async fn with_employee_name(&self, event: &Event) -> CommsResult<Option<Event>> {
        let Some(payload) = event.payload.as_object() else {
            return Ok(None);
        };
        let named = ["employee_name", "agent_name"].iter().any(|k| {
            payload
                .get(*k)
                .and_then(serde_json::Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
        });
        let Some(employee) = payload
            .get("employee_id")
            .and_then(serde_json::Value::as_str)
            .and_then(|s| s.parse::<aai_core::id::EmployeeId>().ok())
        else {
            return Ok(None);
        };
        if named {
            return Ok(None);
        }
        let row: Option<(String,)> = sqlx::query_as("SELECT name FROM employees WHERE id = ?")
            .bind(employee.to_string())
            .fetch_optional(self.pool())
            .await?;
        let Some((name,)) = row.filter(|(n,)| !n.trim().is_empty()) else {
            return Ok(None);
        };
        let mut named_event = event.clone();
        if let Some(o) = named_event.payload.as_object_mut() {
            o.insert("employee_name".into(), serde_json::Value::String(name));
        }
        Ok(Some(named_event))
    }

    /// Turn every relevant event on the bus into a notification until the bus
    /// closes. Run it on its own task: `tokio::spawn(service.clone().forward_bus_events())`.
    ///
    /// A failure to record one notification is logged and does not stop the
    /// forwarder; if the subscriber lags, the number of missed events is logged.
    pub async fn forward_bus_events(self) {
        let mut rx = self.inner.bus.subscribe();
        loop {
            match rx.recv().await {
                Ok(event) => {
                    if let Err(error) = self.notify_event(&event).await {
                        tracing::error!(kind = ?event.kind, %error, "failed to record notification for event");
                    }
                }
                Err(broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "notification forwarder lagged behind the event bus");
                }
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    }

    // ---- reading --------------------------------------------------------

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

    async fn stamp(&self, sql: &'static str, id: NotificationId) -> CommsResult<Notification> {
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

    fn pool(&self) -> &sqlx::SqlitePool {
        self.inner.db.pool()
    }
}

/// The audit record of a recorded notification: ids, kind, severity and
/// the toast decision. Title and body are left out on purpose: they are
/// built from free-form payloads (error messages, task names, reviewer
/// words) and may hold sensitive content; the notification itself is the
/// place to read them.
fn created_event(delivery: &Delivery) -> Event {
    let n = &delivery.notification;
    Event::new(
        EventKind::NotificationCreated,
        format!(
            "Notification recorded ({}, {})",
            n.kind.as_str(),
            n.severity.as_str()
        ),
        serde_json::json!({
            "notification_id": n.id,
            "kind": n.kind.as_str(),
            "severity": n.severity.as_str(),
            "toast": delivery.toast,
            "task_id": n.entities.task,
            "project_id": n.entities.project,
            "employee_id": n.entities.employee,
            "company_id": n.entities.company,
            "account_id": n.entities.account,
        }),
    )
}

fn notification_from_row(r: &SqliteRow) -> CommsResult<Notification> {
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
