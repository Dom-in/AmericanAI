//! The schema contract: the tables and columns of other crates that the
//! analytics queries read. If a migration renames or drops one of these, this
//! test names it (the README lists the same contract with what each column is
//! used for).

use aai_storage::Db;
use sqlx::Row;
use std::collections::BTreeSet;

const CONTRACT: &[(&str, &[&str])] = &[
    ("companies", &["id", "name", "monthly_budget_usd"]),
    ("departments", &["id", "company_id", "name"]),
    (
        "employees",
        &[
            "id",
            "company_id",
            "department_id",
            "name",
            "title",
            "status",
        ],
    ),
    (
        "projects",
        &["id", "company_id", "name", "status", "created_at"],
    ),
    (
        "tasks",
        &[
            "id",
            "company_id",
            "project_id",
            "parent_id",
            "department_id",
            "assignee_id",
            "title",
            "priority",
            "status",
            "spec",
            "deadline",
            "created_at",
            "completed_at",
            "status_reason",
            "milestone_id",
            "started_at",
            "status_changed_at",
            "category",
        ],
    ),
    (
        "task_status_history",
        &[
            "seq",
            "task_id",
            "company_id",
            "from_status",
            "to_status",
            "at",
            "reason",
            "failure_category",
        ],
    ),
    ("task_dependencies", &["task_id", "depends_on_id"]),
    ("task_dependency_overrides", &["task_id", "depends_on_id"]),
    (
        "task_milestones",
        &[
            "id",
            "project_id",
            "name",
            "phase",
            "due_date",
            "reached_at",
            "first_reached_at",
            "sort_order",
            "created_at",
        ],
    ),
    (
        "provider_accounts",
        &[
            "id",
            "provider",
            "priority",
            "created_at",
            "display_name",
            "enabled",
            "monthly_limit_usd",
            "health",
        ],
    ),
    ("models", &["account_id", "model_id", "info", "overrides"]),
    (
        "model_usage",
        &[
            "at",
            "account_id",
            "model_id",
            "employee_id",
            "task_id",
            "purpose",
            "input_tokens",
            "output_tokens",
            "cost_usd",
            "latency_ms",
            "success",
            "error_kind",
            "cache_read_tokens",
            "cache_write_tokens",
        ],
    ),
    (
        "router_model_stats",
        &[
            "account_id",
            "model_id",
            "task_kind",
            "requests",
            "successes",
            "total_latency_ms",
            "known_cost_usd",
            "verified_passes",
            "verified_failures",
            "updated_at",
        ],
    ),
    ("events", &["id", "kind", "at", "summary", "payload"]),
    (
        "agent_runs",
        &[
            "id",
            "employee_id",
            "company_id",
            "task_id",
            "status",
            "state",
            "created_at",
            "finished_at",
        ],
    ),
    (
        "tool_executions",
        &["run_id", "tool", "effect", "status", "started_at"],
    ),
    (
        "tool_audit",
        &["at", "employee_id", "outcome", "duration_ms"],
    ),
    ("tool_approvals", &["company_id", "status"]),
    ("handovers", &["run_id", "employee_id", "report", "at"]),
    (
        "automation_runs",
        &["id", "workflow_id", "status", "finished_at"],
    ),
    ("automation_step_runs", &["run_id", "output"]),
    (
        "analytics_report_definitions",
        &[
            "id",
            "company_id",
            "name",
            "definition",
            "created_at",
            "updated_at",
        ],
    ),
    (
        "analytics_report_snapshots",
        &[
            "id",
            "definition_id",
            "company_id",
            "title",
            "range_start",
            "range_end",
            "generated_at",
            "report",
            "created_at",
        ],
    ),
    (
        "analytics_report_schedules",
        &[
            "id",
            "definition_id",
            "cadence",
            "enabled",
            "next_run_at",
            "last_run_at",
            "last_snapshot_id",
            "created_at",
            "updated_at",
        ],
    ),
];

#[tokio::test]
async fn every_table_and_column_the_queries_read_exists() {
    let db = Db::open_in_memory().await.unwrap();
    let mut missing = Vec::new();
    for (table, columns) in CONTRACT {
        let rows = sqlx::query("SELECT name FROM pragma_table_info(?)")
            .bind(*table)
            .fetch_all(db.pool())
            .await
            .unwrap();
        let have: BTreeSet<String> = rows.iter().map(|r| r.get::<String, _>("name")).collect();
        if have.is_empty() {
            missing.push(format!("table {table}"));
            continue;
        }
        for c in *columns {
            if !have.contains(*c) {
                missing.push(format!("{table}.{c}"));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "the analytics schema contract is broken: {missing:?}"
    );
}

#[tokio::test]
async fn the_analytics_indexes_and_snapshot_trigger_are_installed() {
    let db = Db::open_in_memory().await.unwrap();
    let names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM sqlite_master WHERE name LIKE '%analytics%' AND type IN ('index', 'trigger')")
            .fetch_all(db.pool())
            .await
            .unwrap();
    for expected in [
        "analytics_report_snapshots_immutable",
        "idx_analytics_usage_task",
        "idx_analytics_usage_employee",
        "idx_analytics_events_kind_at",
        "idx_analytics_tasks_completed",
        "idx_analytics_task_history_to",
        "idx_analytics_runs_created",
        "idx_analytics_runs_company",
        "idx_analytics_tool_exec_started",
        "idx_analytics_tool_audit_at",
        "idx_analytics_handovers_at",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "{expected} is missing: {names:?}"
        );
    }
}
