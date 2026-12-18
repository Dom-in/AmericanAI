//! Volume test: ~50k usage rows, ~5k tasks with history and ~5k events.
//!
//! The timings are printed (`cargo test -p aai-analytics -- --nocapture
//! main_queries_stay_fast`). The assertions use a generous ceiling: they catch
//! a query that stopped using its index, not a slow machine.

use crate::seed::{World, at, march};
use aai_analytics::resources::usage::UsageGroup;
use aai_analytics::workforce::WorkforceGroup;
use aai_analytics::{Bucket, BuiltinReport, Filter, Page, UtcOffset};
use aai_storage::ts;
use std::time::{Duration, Instant};

const USAGE_ROWS: i64 = 50_000;
const TASKS: i64 = 5_000;
const EVENTS: i64 = 5_000;
const CEILING: Duration = Duration::from_secs(10);

/// Rows are generated inside SQLite with recursive CTEs, spread evenly over
/// March 2026 (the 20 days before `seed::now()`).
async fn seed_volume(w: &World) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut employees = Vec::new();
    let dept_a = w.department("Engineering").await;
    let dept_b = w.department("Research").await;
    for i in 0..20 {
        let d = if i % 2 == 0 { dept_a } else { dept_b };
        employees.push(
            w.employee(&format!("Employee {i}"), Some(d))
                .await
                .to_string(),
        );
    }
    let mut accounts = Vec::new();
    for (i, provider) in ["anthropic", "openai", "openrouter", "ollama"]
        .iter()
        .enumerate()
    {
        accounts.push(
            w.account(&format!("Account {i}"), provider, Some(500.0))
                .await
                .to_string(),
        );
    }
    let mut projects = Vec::new();
    for i in 0..10 {
        projects.push(
            w.project(&format!("Project {i}"), "active", "2026-02-01T00:00:00Z")
                .await
                .to_string(),
        );
    }
    let pool = w.pool();
    let company = w.company.to_string();
    let start = ts(at("2026-03-01T00:00:00Z"));
    // Lookup tables so the generated rows reference real ids.
    for (table, ids) in [
        ("perf_emp", &employees),
        ("perf_acc", &accounts),
        ("perf_proj", &projects),
    ] {
        let create = match table {
            "perf_emp" => "CREATE TEMP TABLE perf_emp (n INTEGER PRIMARY KEY, id TEXT NOT NULL)",
            "perf_acc" => "CREATE TEMP TABLE perf_acc (n INTEGER PRIMARY KEY, id TEXT NOT NULL)",
            _ => "CREATE TEMP TABLE perf_proj (n INTEGER PRIMARY KEY, id TEXT NOT NULL)",
        };
        sqlx::query(create).execute(pool).await.unwrap();
        let insert = match table {
            "perf_emp" => "INSERT INTO perf_emp (n, id) VALUES (?, ?)",
            "perf_acc" => "INSERT INTO perf_acc (n, id) VALUES (?, ?)",
            _ => "INSERT INTO perf_proj (n, id) VALUES (?, ?)",
        };
        for (n, id) in ids.iter().enumerate() {
            sqlx::query(insert)
                .bind(n as i64)
                .bind(id)
                .execute(pool)
                .await
                .unwrap();
        }
    }

    // Tasks: 60% completed (with a completion time), the rest spread over open states.
    sqlx::query(
        "WITH RECURSIVE seq(n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM seq WHERE n + 1 < ?1)
         INSERT INTO tasks (id, company_id, project_id, assignee_id, title, priority, status, spec,
                            created_at, updated_at, started_at, completed_at, status_changed_at)
         SELECT printf('task-%06d', n), ?2,
                (SELECT id FROM perf_proj WHERE perf_proj.n = seq.n % 10),
                (SELECT id FROM perf_emp WHERE perf_emp.n = seq.n % 20),
                printf('Task %d', n), 'normal',
                CASE WHEN n % 10 < 6 THEN 'completed' WHEN n % 10 = 6 THEN 'in_progress'
                     WHEN n % 10 = 7 THEN 'ready' WHEN n % 10 = 8 THEN 'blocked' ELSE 'failed' END,
                '{\"kind\":\"rust_development\",\"estimated_effort\":2.0}',
                strftime('%Y-%m-%dT%H:%M:%fZ', ?3, printf('+%d seconds', n * 300)),
                strftime('%Y-%m-%dT%H:%M:%fZ', ?3, printf('+%d seconds', n * 300)),
                strftime('%Y-%m-%dT%H:%M:%fZ', ?3, printf('+%d seconds', n * 300 + 600)),
                CASE WHEN n % 10 < 6 THEN strftime('%Y-%m-%dT%H:%M:%fZ', ?3, printf('+%d seconds', n * 300 + 7200)) END,
                strftime('%Y-%m-%dT%H:%M:%fZ', ?3, printf('+%d seconds', n * 300 + 7200))
         FROM seq",
    )
    .bind(TASKS)
    .bind(&company)
    .bind(&start)
    .execute(pool)
    .await
    .unwrap();
    // Two history rows per task: started, then its final state.
    sqlx::query(
        "INSERT INTO task_status_history (task_id, company_id, from_status, to_status, at, actor, cause)
         SELECT id, company_id, 'ready', 'in_progress', started_at, '{\"kind\":\"system\"}', 'transition'
         FROM tasks WHERE id LIKE 'task-%'",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO task_status_history (task_id, company_id, from_status, to_status, at, actor, cause)
         SELECT id, company_id, 'in_progress', status, status_changed_at, '{\"kind\":\"system\"}', 'transition'
         FROM tasks WHERE id LIKE 'task-%' AND status IN ('completed', 'blocked', 'failed')",
    )
    .execute(pool)
    .await
    .unwrap();

    // Usage: one request every 33 seconds; 1 in 7 has no recorded cost, 1 in 25 failed.
    sqlx::query(
        "WITH RECURSIVE seq(n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM seq WHERE n + 1 < ?1)
         INSERT INTO model_usage (id, at, account_id, model_id, employee_id, task_id, purpose, input_tokens,
                                  output_tokens, cost_usd, latency_ms, success, error_kind)
         SELECT printf('usage-%07d', n),
                strftime('%Y-%m-%dT%H:%M:%fZ', ?2, printf('+%d seconds', n * 33)),
                (SELECT id FROM perf_acc WHERE perf_acc.n = seq.n % 4),
                printf('model-%d', n % 6),
                (SELECT id FROM perf_emp WHERE perf_emp.n = seq.n % 20),
                printf('task-%06d', n % ?3),
                'work',
                CASE WHEN n % 25 = 0 THEN NULL ELSE 1000 + n % 500 END,
                CASE WHEN n % 25 = 0 THEN NULL ELSE 200 + n % 100 END,
                CASE WHEN n % 25 = 0 OR n % 7 = 0 THEN NULL ELSE 0.01 END,
                200 + n % 3000,
                n % 25 != 0,
                CASE WHEN n % 25 = 0 THEN 'rate_limited' END
         FROM seq",
    )
    .bind(USAGE_ROWS)
    .bind(&start)
    .bind(TASKS)
    .execute(pool)
    .await
    .unwrap();

    // Events: status changes, model requests and account health flips.
    sqlx::query(
        "WITH RECURSIVE seq(n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM seq WHERE n + 1 < ?1)
         INSERT INTO events (id, kind, at, summary, payload)
         SELECT printf('event-%06d', n),
                CASE n % 5 WHEN 0 THEN 'task_status_changed' WHEN 1 THEN 'model_request_completed'
                           WHEN 2 THEN 'agent_status_changed' WHEN 3 THEN 'account_health_changed'
                           ELSE 'task_created' END,
                strftime('%Y-%m-%dT%H:%M:%fZ', ?2, printf('+%d seconds', n * 330)),
                'seeded event',
                CASE n % 5
                  WHEN 3 THEN json_object('account_id', (SELECT id FROM perf_acc WHERE perf_acc.n = seq.n % 4),
                                          'status', CASE WHEN n % 2 = 0 THEN 'healthy' ELSE 'unavailable' END,
                                          'error_kind', 'rate_limited')
                  WHEN 2 THEN json_object('company_id', ?3, 'run_id', printf('run-%d', n % 50),
                                          'employee_id', (SELECT id FROM perf_emp WHERE perf_emp.n = seq.n % 20),
                                          'status', CASE WHEN n % 4 = 0 THEN 'working' ELSE 'blocked' END)
                  ELSE json_object('company_id', ?3,
                                   'employee_id', (SELECT id FROM perf_emp WHERE perf_emp.n = seq.n % 20))
                END
         FROM seq",
    )
    .bind(EVENTS)
    .bind(&start)
    .bind(&company)
    .execute(pool)
    .await
    .unwrap();
    (employees, accounts, projects)
}

async fn count(w: &World, table: &'static str) -> i64 {
    let sql = match table {
        "model_usage" => "SELECT COUNT(*) FROM model_usage",
        "tasks" => "SELECT COUNT(*) FROM tasks",
        "task_status_history" => "SELECT COUNT(*) FROM task_status_history",
        _ => "SELECT COUNT(*) FROM events",
    };
    sqlx::query_scalar(sql).fetch_one(w.pool()).await.unwrap()
}

macro_rules! timed {
    ($timings:expr, $name:expr, $call:expr) => {{
        let started = Instant::now();
        let out = $call.await.unwrap();
        $timings.push(($name, started.elapsed()));
        out
    }};
}

#[tokio::test]
async fn main_queries_stay_fast_with_fifty_thousand_usage_rows() {
    let w = World::new().await;
    let seeding = Instant::now();
    let (_employees, accounts, projects) = seed_volume(&w).await;
    let seeding = seeding.elapsed();
    assert_eq!(count(&w, "model_usage").await, USAGE_ROWS);
    assert_eq!(count(&w, "tasks").await, TASKS);
    assert_eq!(count(&w, "events").await, EVENTS);
    let history = count(&w, "task_status_history").await;

    let company = Filter::company(w.company);
    let all = Filter::default();
    let range = march();
    let page = Page::first(50);
    let project = projects[0].parse().unwrap();
    let account = accounts[0].parse().unwrap();
    let mut t: Vec<(&str, Duration)> = Vec::new();

    let overview = timed!(t, "overview(company)", w.svc.overview(w.company, &range));
    let totals = timed!(
        t,
        "usage_totals (unfiltered)",
        w.svc.usage_totals(&all, &range)
    );
    timed!(
        t,
        "usage_totals (company)",
        w.svc.usage_totals(&company, &range)
    );
    timed!(
        t,
        "usage_breakdown by account+model",
        w.svc
            .usage_breakdown(&all, &range, UsageGroup::AccountModel, page)
    );
    timed!(
        t,
        "usage_breakdown by employee (company)",
        w.svc
            .usage_breakdown(&company, &range, UsageGroup::Employee, page)
    );
    let series = timed!(
        t,
        "usage_series by day",
        w.svc.usage_series(&all, &range, Bucket::Day)
    );
    timed!(
        t,
        "usage_series by hour",
        w.svc.usage_series(&all, &range, Bucket::Hour)
    );
    timed!(t, "error_breakdown", w.svc.error_breakdown(&all, &range));
    let latency = timed!(t, "latency percentiles", w.svc.latency(&all, &range));
    timed!(
        t,
        "account_resources",
        w.svc.account_resources(&all, &range)
    );
    timed!(
        t,
        "account_availability",
        w.svc.account_availability(account, &range)
    );
    timed!(
        t,
        "company_budget",
        w.svc.company_budget(w.company, UtcOffset::UTC)
    );
    timed!(
        t,
        "workforce by employee",
        w.svc
            .workforce(&company, &range, WorkforceGroup::Employee, page)
    );
    timed!(
        t,
        "workforce by department",
        w.svc
            .workforce(&company, &range, WorkforceGroup::Department, page)
    );
    timed!(
        t,
        "project_summaries (10 projects)",
        w.svc.project_summaries(w.company, page, UtcOffset::UTC)
    );
    let report = timed!(
        t,
        "project_report",
        w.svc.project_report(project, UtcOffset::UTC)
    );
    timed!(
        t,
        "burn_chart by day",
        w.svc.burn_chart(project, &range, Bucket::Day)
    );
    let activity = timed!(
        t,
        "activity_series by day",
        w.svc.activity_series(&all, &range, Bucket::Day)
    );
    timed!(t, "incidents", w.svc.incidents(&company, &range, page));
    timed!(t, "recovery (MTTR)", w.svc.recovery(&all, &range));
    let weekly = BuiltinReport::WeeklyCompany
        .definition(w.company, None, UtcOffset::UTC)
        .unwrap();
    timed!(
        t,
        "build_report(Weekly company report)",
        w.svc.build_report(&weekly)
    );

    // The numbers are right, not just fast.
    assert_eq!(totals.requests.value, Some(USAGE_ROWS as u64));
    assert_eq!(totals.failed.value, Some(2000));
    assert!(
        totals.cost_usd.lower_bound,
        "1 in 7 successful requests has no recorded cost"
    );
    assert_eq!(totals.cost_usd.coverage.total, 48_000);
    assert_eq!(series.len(), 31);
    assert_eq!(
        series
            .iter()
            .map(|p| p.figures.requests.value.unwrap_or(0))
            .sum::<u64>(),
        USAGE_ROWS as u64
    );
    assert_eq!(
        latency.value.as_ref().map(|d| d.count),
        Some(48_000),
        "latency is over successful requests"
    );
    assert_eq!(
        overview.tasks.value.as_ref().map(|c| c.total),
        Some(TASKS as u64)
    );
    assert_eq!(activity.total.value, Some(EVENTS as u64));
    assert_eq!(report.counts.value.as_ref().map(|c| c.total), Some(500));

    println!(
        "\nanalytics timings on this machine (in-memory SQLite, one connection, debug or release as built):"
    );
    println!(
        "  rows: {USAGE_ROWS} model_usage, {TASKS} tasks, {history} task_status_history, {EVENTS} events"
    );
    println!("  seeding: {seeding:.2?}");
    for (name, d) in &t {
        println!("  {name:<42} {d:>10.2?}");
    }
    for (name, d) in &t {
        assert!(
            *d < CEILING,
            "{name} took {d:?}, over the {CEILING:?} ceiling"
        );
    }
}
