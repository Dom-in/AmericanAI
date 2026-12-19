//! Spending, from recorded costs only. Calls whose price was unknown were
//! recorded without a cost; they are never estimated, so every figure here
//! is "at least".

use super::{Ctx, short, usd};
use crate::error::{CheckResult, parse_json};
use crate::finding::{Finding, Fix, Severity, Subject};
use crate::{ids, sql};
use aai_org::EmployeeProfile;
use chrono::{Datelike, TimeZone, Utc};

pub(crate) async fn run(cx: &Ctx<'_>) -> CheckResult<Vec<Finding>> {
    let mut out = Vec::new();
    outliers(cx, &mut out).await?;
    employee_caps(cx, &mut out).await?;
    budgets(cx, &mut out).await?;
    Ok(out)
}

fn median(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    }
}

fn task_subject(id: String, title: Option<String>) -> Subject {
    Subject::new("task", id, title.map(|t| short(&t, 80)))
}

async fn outliers(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let c = cx.config;
    let rows: Vec<(String, Option<String>, f64, i64)> = sqlx::query_as(sql::TASK_COSTS)
        .bind(cx.since(chrono::Duration::days(i64::from(c.cost_window_days))))
        .fetch_all(cx.pool)
        .await?;
    if rows.len() < c.outlier_min_tasks as usize {
        return Ok(());
    }
    let mut costs: Vec<f64> = rows.iter().map(|r| r.2).collect();
    costs.sort_by(f64::total_cmp);
    let typical = median(&costs);
    for (task, title, cost, calls) in rows {
        if cost < c.outlier_min_usd || cost < typical * c.outlier_multiple {
            continue;
        }
        out.push(
            Finding::new(
                ids::TASK_COST_OUTLIER,
                Severity::Warn,
                format!("A task cost {} — far more than usual", usd(cost)),
            )
            .explain(format!(
                "Over the last {} days a typical task cost {}. This one cost at least {:.0} times \
                 that. It may be looping, using a larger model than needed, or simply be a big \
                 task; worth a look.",
                c.cost_window_days,
                usd(typical),
                (cost / typical.max(0.01)).floor().min(9999.0)
            ))
            .about(task_subject(task.clone(), title))
            .detail(format!("{calls} priced model call(s)"))
            .fix(Fix::open("Open the task", format!("/tasks/{task}"))),
        );
    }
    Ok(())
}

async fn employee_caps(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    type Row = (String, String, String, String, Option<String>, f64);
    let rows: Vec<Row> = sqlx::query_as(sql::EMPLOYEE_TASK_COSTS)
        .bind(cx.since(chrono::Duration::days(i64::from(
            cx.config.cost_window_days,
        ))))
        .fetch_all(cx.pool)
        .await?;
    for (employee, name, profile, task, title, cost) in rows {
        let profile: EmployeeProfile = parse_json("profile of employee", &employee, &profile)?;
        let Some(cap) = profile.model_policy.max_cost_per_task_usd else {
            continue;
        };
        if cost <= cap {
            continue;
        }
        out.push(
            Finding::new(
                ids::TASK_OVER_EMPLOYEE_CAP,
                Severity::Warn,
                format!(
                    "{name} spent {} on one task, over their {} limit",
                    usd(cost),
                    usd(cap)
                ),
            )
            .explain(
                "The employee's model policy sets a maximum cost per task, and the recorded cost \
                 of this task is above it. Nothing enforces that limit yet (model routing does \
                 not use it), so check the task and the models this employee uses.",
            )
            .about(task_subject(task.clone(), title))
            .detail(format!("employee {name} ({employee})"))
            .fix(Fix::open(
                "Open the employee",
                format!("/employees/{employee}"),
            )),
        );
    }
    Ok(())
}

async fn budgets(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let month_start = Utc
        .with_ymd_and_hms(cx.now.year(), cx.now.month(), 1, 0, 0, 0)
        .single()
        .ok_or_else(|| crate::error::CheckError::Corrupt("start of this month".into()))?;
    let rows: Vec<(String, String, f64, f64, i64)> = sqlx::query_as(sql::COMPANY_MONTH_SPEND)
        .bind(aai_storage::ts(month_start))
        .fetch_all(cx.pool)
        .await?;
    for (id, name, budget, spent, unpriced) in rows {
        let ratio = if budget > 0.0 {
            spent / budget
        } else {
            f64::INFINITY
        };
        let severity = if spent > budget {
            Severity::High
        } else if spent > 0.0 && ratio >= cx.config.budget_warn_fraction {
            Severity::Warn
        } else {
            continue;
        };
        let title = if severity == Severity::High {
            format!("{name} is over its monthly budget")
        } else {
            format!(
                "{name} has used {:.0}% of its monthly budget",
                ratio * 100.0
            )
        };
        let mut f = Finding::new(ids::COMPANY_OVER_BUDGET, severity, title)
            .explain(
                "Recorded model costs this calendar month (UTC) have reached the company's \
                 budget. The budget is shown, not enforced: work continues until you pause it or \
                 change models.",
            )
            .about(Subject::new("company", id, Some(name)))
            .detail(format!("spent at least {} of {}", usd(spent), usd(budget)))
            .fix(Fix::open("Open analytics", "/analytics"));
        if unpriced > 0 {
            f = f.detail(format!(
                "{unpriced} call(s) had no known price and are not counted"
            ));
        }
        out.push(f);
    }
    Ok(())
}
