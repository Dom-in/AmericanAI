//! Paged, filterable reads of the durable event log, with the names of the
//! companies, employees and tasks the events refer to.
//!
//! Events carry ids in their payloads (`company_id`, `employee_id`,
//! `assignee_id`, `task_id`), by the convention every subsystem follows. The
//! filters match those fields; a company filter also matches events that name
//! only an employee or a task of that company (model requests, for example).

use crate::AppCore;
use crate::company_scope::ShownCompanies;
use aai_core::id::{CompanyId, EmployeeId, EventId, TaskId};
use aai_core::{CoreResult, Event, EventKind};
use aai_storage::sqlx::{self, Row};
use aai_storage::{StorageError, parse_ts, ts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Position in the log: events strictly older than this one are returned.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ActivityCursor {
    pub at: DateTime<Utc>,
    pub id: EventId,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActivityQuery {
    /// Page size, 1 to 200. Defaults to 50.
    pub limit: Option<i64>,
    pub before: Option<ActivityCursor>,
    /// Empty means every kind.
    pub kinds: Vec<EventKind>,
    /// Events about this company, its employees or its tasks.
    pub company: Option<CompanyId>,
    /// Events naming this employee (as the subject or the assignee).
    pub employee: Option<EmployeeId>,
    pub task: Option<TaskId>,
    /// Inclusive lower bound on the event time.
    pub since: Option<DateTime<Utc>>,
}

/// A name for an employee, with where they work.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EmployeeName {
    pub name: String,
    pub title: String,
    pub company_id: String,
}

/// A task title, with its company.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TaskName {
    pub title: String,
    pub company_id: String,
}

/// Names of everything the page's events refer to, keyed by id. An id that
/// is missing here belongs to something since deleted.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ActivityNames {
    pub companies: BTreeMap<String, String>,
    /// Companies the owner deleted, under the name they had. Their employees
    /// are in `employees` too, without a job title.
    pub deleted_companies: BTreeMap<String, String>,
    pub employees: BTreeMap<String, EmployeeName>,
    pub tasks: BTreeMap<String, TaskName>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityPage {
    /// Newest first.
    pub events: Vec<Event>,
    /// Present when older events exist; pass it back as `before`.
    pub next: Option<ActivityCursor>,
    pub names: ActivityNames,
}

// Each field is read through the same `json_valid` guard. `TASK` must stay
// identical to the expression of `idx_events_payload_task` (migration 0015)
// so the task filter is an index lookup; company, employee and assignee have
// no expression index yet and are scanned (within the other bounds).
const COMPANY: &str =
    "(CASE WHEN json_valid(payload) THEN json_extract(payload, '$.company_id') END)";
const EMPLOYEE: &str =
    "(CASE WHEN json_valid(payload) THEN json_extract(payload, '$.employee_id') END)";
const ASSIGNEE: &str =
    "(CASE WHEN json_valid(payload) THEN json_extract(payload, '$.assignee_id') END)";
const TASK: &str = "(CASE WHEN json_valid(payload) THEN json_extract(payload, '$.task_id') END)";

impl AppCore {
    pub async fn activity(&self, q: ActivityQuery) -> CoreResult<ActivityPage> {
        self.activity_shown(q, &ShownCompanies::All).await
    }

    /// The events of the companies in `shown` only. An event that names
    /// anything of another company (its task, employee or assignee), or no
    /// company at all, is left out, not blanked.
    pub(crate) async fn activity_shown(
        &self,
        q: ActivityQuery,
        shown: &ShownCompanies,
    ) -> CoreResult<ActivityPage> {
        let limit = q.limit.unwrap_or(50).clamp(1, 200);
        // Assembled from constant fragments only; every value is bound.
        let mut sql = String::from("SELECT id, kind, at, summary, payload FROM events WHERE 1 = 1");
        let mut binds: Vec<String> = Vec::new();
        if let Some(c) = q.before {
            sql.push_str(" AND (at < ? OR (at = ? AND id < ?))");
            binds.extend([ts(c.at), ts(c.at), c.id.to_string()]);
        }
        if !q.kinds.is_empty() {
            let kinds = q
                .kinds
                .iter()
                .map(kind_str)
                .collect::<Result<Vec<_>, _>>()?;
            sql.push_str(&format!(
                " AND kind IN ({})",
                vec!["?"; kinds.len()].join(", ")
            ));
            binds.extend(kinds);
        }
        if let Some(company) = q.company {
            sql.push_str(&format!(
                " AND ({COMPANY} = ? OR {TASK} IN (SELECT id FROM tasks WHERE company_id = ?) \
                 OR {EMPLOYEE} IN (SELECT id FROM employees WHERE company_id = ?))"
            ));
            binds.extend([
                company.to_string(),
                company.to_string(),
                company.to_string(),
            ]);
        }
        if let ShownCompanies::Only(ids) = shown {
            let list = vec!["?"; ids.len()].join(", ");
            let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
            let tasks = format!("(SELECT id FROM tasks WHERE company_id IN ({list}))");
            let staff = format!("(SELECT id FROM employees WHERE company_id IN ({list}))");
            sql.push_str(&format!(
                " AND COALESCE({COMPANY}, {TASK}, {EMPLOYEE}) IS NOT NULL \
                 AND ({COMPANY} IS NULL OR {COMPANY} IN ({list})) \
                 AND ({TASK} IS NULL OR {TASK} IN {tasks}) \
                 AND ({EMPLOYEE} IS NULL OR {EMPLOYEE} IN {staff}) \
                 AND ({ASSIGNEE} IS NULL OR {ASSIGNEE} IN {staff})"
            ));
            for _ in 0..4 {
                binds.extend(ids.iter().cloned());
            }
        }
        if let Some(employee) = q.employee {
            sql.push_str(&format!(" AND ({EMPLOYEE} = ? OR {ASSIGNEE} = ?)"));
            binds.extend([employee.to_string(), employee.to_string()]);
        }
        if let Some(task) = q.task {
            sql.push_str(&format!(" AND {TASK} = ?"));
            binds.push(task.to_string());
        }
        if let Some(since) = q.since {
            sql.push_str(" AND at >= ?");
            binds.push(ts(since));
        }
        sql.push_str(&format!(" ORDER BY at DESC, id DESC LIMIT {}", limit + 1));

        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for b in binds {
            query = query.bind(b);
        }
        let rows = query
            .fetch_all(self.db.pool())
            .await
            .map_err(StorageError::from)?;
        let mut events = rows
            .iter()
            .map(event_from)
            .collect::<Result<Vec<_>, StorageError>>()?;
        let has_more = events.len() as i64 > limit;
        events.truncate(limit as usize);
        let next = if has_more {
            events.last().map(|e| ActivityCursor { at: e.at, id: e.id })
        } else {
            None
        };
        let names = self.activity_names(&events).await?;
        Ok(ActivityPage {
            events,
            next,
            names,
        })
    }

    async fn activity_names(&self, events: &[Event]) -> Result<ActivityNames, StorageError> {
        let field = |e: &Event, k: &str| {
            e.payload
                .get(k)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let mut companies = BTreeSet::new();
        let mut employees = BTreeSet::new();
        let mut tasks = BTreeSet::new();
        for e in events {
            companies.extend(field(e, "company_id"));
            employees.extend(field(e, "employee_id"));
            employees.extend(field(e, "assignee_id"));
            tasks.extend(field(e, "task_id"));
        }
        let mut names = ActivityNames::default();
        let pool = self.db.pool();
        for r in select_in(pool, "SELECT id, title, company_id FROM tasks", &tasks).await? {
            let company_id: String = r.get("company_id");
            companies.insert(company_id.clone());
            names.tasks.insert(
                r.get("id"),
                TaskName {
                    title: r.get("title"),
                    company_id,
                },
            );
        }
        for r in select_in(
            pool,
            "SELECT id, name, title, company_id FROM employees",
            &employees,
        )
        .await?
        {
            let company_id: String = r.get("company_id");
            companies.insert(company_id.clone());
            names.employees.insert(
                r.get("id"),
                EmployeeName {
                    name: r.get("name"),
                    title: r.get("title"),
                    company_id,
                },
            );
        }
        for r in select_in(pool, "SELECT id, name FROM companies", &companies).await? {
            names.companies.insert(r.get("id"), r.get("name"));
        }
        // What is still unnamed may be a deleted company's.
        let unnamed = employees
            .iter()
            .filter(|id| !names.employees.contains_key(*id))
            .cloned()
            .collect();
        for r in select_in(
            pool,
            "SELECT id, COALESCE(name, '') AS name, company_id FROM deleted_company_refs",
            &unnamed,
        )
        .await?
        {
            let company_id: String = r.get("company_id");
            companies.insert(company_id.clone());
            names.employees.insert(
                r.get("id"),
                EmployeeName {
                    name: r.get("name"),
                    title: String::new(),
                    company_id,
                },
            );
        }
        companies.retain(|id| !names.companies.contains_key(id));
        for r in select_in(pool, "SELECT id, name FROM deleted_companies", &companies).await? {
            names.deleted_companies.insert(r.get("id"), r.get("name"));
        }
        Ok(names)
    }
}

/// `base WHERE id IN (...)` over a set of ids; nothing when the set is empty.
async fn select_in(
    pool: &sqlx::SqlitePool,
    base: &str,
    ids: &BTreeSet<String>,
) -> Result<Vec<sqlx::sqlite::SqliteRow>, StorageError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!("{base} WHERE id IN ({})", vec!["?"; ids.len()].join(", "));
    let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
    for id in ids {
        q = q.bind(id);
    }
    Ok(q.fetch_all(pool).await?)
}

fn kind_str(k: &EventKind) -> Result<String, StorageError> {
    Ok(serde_json::to_value(k)?
        .as_str()
        .unwrap_or_default()
        .to_string())
}

fn event_from(r: &sqlx::sqlite::SqliteRow) -> Result<Event, StorageError> {
    let id: String = r.get("id");
    let kind: String = r.get("kind");
    Ok(Event {
        id: id
            .parse()
            .map_err(|_| StorageError::Corrupt(format!("event id {id}")))?,
        kind: serde_json::from_value(serde_json::Value::String(kind))?,
        at: parse_ts(r.get("at"))?,
        summary: r.get("summary"),
        payload: serde_json::from_str(r.get("payload"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn seeded() -> AppCore {
        let core = AppCore::open_in_memory().await.unwrap();
        let log = core.db.events();
        for i in 0..7 {
            let kind = if i % 2 == 0 {
                EventKind::AccountConnected
            } else {
                EventKind::ModelsDiscovered
            };
            log.append(&Event::new(
                kind,
                format!("event {i}"),
                serde_json::Value::Null,
            ))
            .await
            .unwrap();
        }
        core
    }

    #[tokio::test]
    async fn pages_walk_the_whole_log_newest_first_without_gaps_or_repeats() {
        let core = seeded().await;
        let mut seen = vec![];
        let mut before = None;
        loop {
            let page = core
                .activity(ActivityQuery {
                    limit: Some(3),
                    before,
                    ..Default::default()
                })
                .await
                .unwrap();
            // Startup writes its own entries first (installing the built-in skills).
            seen.extend(
                page.events
                    .iter()
                    .map(|e| e.summary.clone())
                    .filter(|s| s.starts_with("event ")),
            );
            match page.next {
                Some(c) => before = Some(c),
                None => break,
            }
        }
        assert_eq!(
            seen,
            (0..7)
                .rev()
                .map(|i| format!("event {i}"))
                .collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn kind_filter_applies_before_paging() {
        let core = seeded().await;
        let page = core
            .activity(ActivityQuery {
                limit: Some(2),
                kinds: vec![EventKind::ModelsDiscovered],
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(
            page.events
                .iter()
                .map(|e| e.summary.as_str())
                .collect::<Vec<_>>(),
            vec!["event 5", "event 3"]
        );
        let rest = core
            .activity(ActivityQuery {
                limit: Some(2),
                before: page.next,
                kinds: vec![EventKind::ModelsDiscovered],
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(rest.events.len(), 1);
        assert!(rest.next.is_none());
    }

    #[tokio::test]
    async fn filters_match_payload_ids_and_names_are_resolved() {
        use aai_org::{NewCompany, NewEmployee, RoleKind};
        use aai_tasks::NewTask;
        let core = AppCore::open_in_memory().await.unwrap();
        let studio = core
            .org
            .create_company(NewCompany::named("Studio"))
            .await
            .unwrap()
            .id;
        let other = core
            .org
            .create_company(NewCompany::named("Other"))
            .await
            .unwrap()
            .id;
        let ada = core
            .org
            .hire_employee(NewEmployee::new(
                studio,
                "Ada",
                "Writer",
                RoleKind::Specialist,
            ))
            .await
            .unwrap()
            .id;
        let task = core
            .owner_tasks()
            .create_task(NewTask::new(studio, "Write the brief"))
            .await
            .unwrap()
            .id;
        let log = core.db.events();
        let add = |summary: &str, payload: serde_json::Value| {
            Event::new(
                EventKind::ModelRequestCompleted,
                format!("test: {summary}"),
                payload,
            )
        };
        // A model request names only the employee and the task.
        log.append(&add(
            "request",
            serde_json::json!({"employee_id": ada, "task_id": task}),
        ))
        .await
        .unwrap();
        log.append(&add(
            "assigned",
            serde_json::json!({"company_id": studio, "assignee_id": ada}),
        ))
        .await
        .unwrap();
        log.append(&add("elsewhere", serde_json::json!({"company_id": other})))
            .await
            .unwrap();
        log.append(&add("nothing", serde_json::Value::Null))
            .await
            .unwrap();

        let summaries = |page: &ActivityPage| {
            page.events
                .iter()
                .map(|e| e.summary.as_str())
                .filter(|s| s.starts_with("test: "))
                .map(|s| s.trim_start_matches("test: ").to_string())
                .collect::<Vec<_>>()
        };
        let q = |f: fn(&mut ActivityQuery)| {
            let mut q = ActivityQuery {
                kinds: vec![EventKind::ModelRequestCompleted],
                ..Default::default()
            };
            f(&mut q);
            q
        };
        let mut by_company = q(|_| {});
        by_company.company = Some(studio);
        let page = core.activity(by_company).await.unwrap();
        assert_eq!(summaries(&page), vec!["assigned", "request"]);
        assert_eq!(
            page.names.companies.get(&studio.to_string()).unwrap(),
            "Studio"
        );
        assert_eq!(
            page.names.employees.get(&ada.to_string()).unwrap().name,
            "Ada"
        );
        assert_eq!(
            page.names.tasks.get(&task.to_string()).unwrap().title,
            "Write the brief"
        );

        let mut by_employee = q(|_| {});
        by_employee.employee = Some(ada);
        assert_eq!(
            summaries(&core.activity(by_employee).await.unwrap()),
            vec!["assigned", "request"]
        );
        let mut by_task = q(|_| {});
        by_task.task = Some(task);
        assert_eq!(
            summaries(&core.activity(by_task).await.unwrap()),
            vec!["request"]
        );

        let mut later = q(|_| {});
        later.since = Some(aai_core::now() + chrono::Duration::minutes(1));
        assert!(summaries(&core.activity(later).await.unwrap()).is_empty());
        let all = core.activity(q(|_| {})).await.unwrap();
        assert_eq!(summaries(&all).len(), 4);
    }

    #[tokio::test]
    async fn the_task_filter_uses_the_payload_index() {
        let core = AppCore::open_in_memory().await.unwrap();
        let plan = sqlx::query(sqlx::AssertSqlSafe(format!(
            "EXPLAIN QUERY PLAN SELECT id FROM events WHERE {TASK} = ? ORDER BY at DESC, id DESC"
        )))
        .bind("x")
        .fetch_all(core.db.pool())
        .await
        .unwrap()
        .iter()
        .map(|r| r.get::<String, _>("detail"))
        .collect::<Vec<_>>()
        .join("; ");
        assert!(plan.contains("idx_events_payload_task"), "{plan}");
    }
}
