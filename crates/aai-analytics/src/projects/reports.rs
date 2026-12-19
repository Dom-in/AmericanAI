//! Building project reports, burn charts and summaries from loaded rows.

use super::load::*;
use super::*;

pub(super) fn risk_input(
    project: &ProjectRow,
    tasks: &[TaskRow],
    costs: &HashMap<String, Option<f64>>,
    dependencies: Vec<RiskDependency>,
    milestones: &[MilestoneRow],
    last_status_change: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> RiskInput {
    RiskInput {
        project_status: project.status.clone(),
        tasks: tasks
            .iter()
            .map(|t| RiskTask {
                id: t.progress.id.clone(),
                title: t.title.clone(),
                status: t.progress.status.clone(),
                assigned: t.assigned,
                priority: t.priority.clone(),
                deadline: t.progress.deadline,
                status_since: t.status_changed_at,
                status_reason: t.status_reason.clone(),
                budget_usd: t.budget_usd,
                known_cost_usd: costs.get(&t.progress.id).copied().flatten(),
            })
            .collect(),
        dependencies,
        milestones: milestones
            .iter()
            .map(|m| RiskMilestone {
                id: m.id.clone(),
                name: m.name.clone(),
                due_date: m.due_date,
                reached_at: m.reached_at,
            })
            .collect(),
        last_status_change,
        now,
    }
}

pub(super) fn milestone_statuses(
    milestones: Vec<MilestoneRow>,
    tasks: &[TaskRow],
    now: DateTime<Utc>,
) -> Vec<MilestoneStatus> {
    milestones
        .into_iter()
        .map(|m| {
            let own: Vec<ProgressTask> = tasks
                .iter()
                .filter(|t| t.milestone_id.as_deref() == Some(m.id.as_str()))
                .map(|t| t.progress.clone())
                .collect();
            MilestoneStatus {
                overdue: m.reached_at.is_none() && m.due_date.is_some_and(|d| d < now),
                counts: Measured::computed(count_tasks(&own, now), own.len() as u64, "tasks"),
                completion: match completion(&own) {
                    Some(c) => Measured::computed(c, own.len() as u64, "tasks"),
                    None if own.is_empty() => Measured::unknown_with(
                        "no task is attached to this milestone",
                        Coverage::none("tasks"),
                    ),
                    None => Measured::unknown_with(
                        "every task of the milestone is cancelled",
                        Coverage::new(0, own.len() as u64, "tasks"),
                    ),
                },
                id: m.id,
                name: m.name,
                phase: m.phase,
                due_date: m.due_date,
                reached_at: m.reached_at,
                first_reached_at: m.first_reached_at,
            }
        })
        .collect()
}

/// Completions per week: the last [`THROUGHPUT_WEEKS`] complete weeks that
/// started on or after the project's creation, plus the running week.
pub(super) fn throughput(
    tasks: &[TaskRow],
    project_created: DateTime<Utc>,
    now: DateTime<Utc>,
    offset: UtcOffset,
) -> AnalyticsResult<Vec<ThroughputPoint>> {
    let this_week = Bucket::Week.floor(now, offset);
    let earliest = this_week - Duration::weeks(THROUGHPUT_WEEKS as i64);
    let first = Bucket::Week.floor(project_created, offset).max(earliest);
    let range = TimeRange {
        start: first,
        end: Bucket::Week.next(this_week, offset),
        offset,
        open_start: false,
    };
    Ok(Bucket::Week
        .series(&range, None)?
        .into_iter()
        .map(|week| {
            let completed = tasks
                .iter()
                .filter(|t| {
                    t.completed_at
                        .is_some_and(|c| c >= week.start && c < week.end)
                })
                .count() as u64;
            ThroughputPoint {
                partial: week.end > now,
                week,
                completed,
            }
        })
        .collect())
}

pub(crate) async fn project_report(
    pool: &SqlitePool,
    project: ProjectId,
    now: DateTime<Utc>,
    offset: UtcOffset,
) -> AnalyticsResult<ProjectReport> {
    let p = load_project(pool, project).await?;
    let tasks = load_tasks(pool, &p.id).await?;
    let costs = task_costs(pool, &p.id).await?;
    let dependencies = load_dependencies(pool, &p.id).await?;
    let milestones = load_milestones(pool, &p.id).await?;
    let (last_change, _) = history_facts(pool, &p.id).await?;
    let progress: Vec<ProgressTask> = tasks.iter().map(|t| t.progress.clone()).collect();
    let risk = risk::assess(&risk_input(
        &p,
        &tasks,
        &costs,
        dependencies,
        &milestones,
        last_change,
        now,
    ));

    let all_time = Range::from(RangePreset::AllTime).resolve(now, offset)?;
    let filter = Filter {
        project: Some(project),
        ..Filter::default()
    };
    let usage_to_date = usage::totals(pool, &filter, &all_time).await?.figures();
    let without_usage = tasks
        .iter()
        .filter(|t| !costs.contains_key(&t.progress.id))
        .count() as u64;

    let weeks = throughput(&tasks, p.created_at, now, offset)?;
    let complete_weeks: Vec<u64> = weeks
        .iter()
        .filter(|w| !w.partial)
        .map(|w| w.completed)
        .collect();
    let counts = count_tasks(&progress, now);
    let forecast = if counts.total == 0 {
        Projection::withheld(
            "weeks",
            crate::projection::FORECAST_METHOD,
            0,
            "not enough data: the project has no tasks",
        )
    } else if counts.remaining == 0 {
        Projection::withheld(
            "weeks",
            crate::projection::FORECAST_METHOD,
            complete_weeks.len() as u64,
            "nothing to forecast: no task is unfinished",
        )
    } else {
        forecast_weeks_remaining(&complete_weeks, counts.remaining)
    };
    Ok(ProjectReport {
        project_id: p.id,
        company_id: p.company_id,
        name: p.name,
        status: p.status,
        created_at: p.created_at,
        counts: Measured::computed(counts, progress.len() as u64, "tasks"),
        completion: measured_completion(&progress),
        milestones: milestone_statuses(milestones, &tasks, now),
        usage_to_date,
        tasks_without_usage: Measured::computed(without_usage, tasks.len() as u64, "tasks"),
        risk,
        throughput: weeks,
        forecast,
    })
}

/// When a task was created, completed and cancelled.
pub(super) type Placed = (DateTime<Utc>, Option<DateTime<Utc>>, Option<DateTime<Utc>>);

/// Burn-up / burn-down of a project over a range, from `tasks.created_at`,
/// `tasks.completed_at` and the recorded cancellation time.
pub(crate) async fn burn_chart(
    pool: &SqlitePool,
    project: ProjectId,
    range: &TimeRange,
    bucket: Bucket,
    now: DateTime<Utc>,
) -> AnalyticsResult<BurnChart> {
    let p = load_project(pool, project).await?;
    let tasks = load_tasks(pool, &p.id).await?;
    let (_, cancelled_at) = history_facts(pool, &p.id).await?;
    // (created, completed, cancelled) per task that can be placed in time.
    let mut placed: Vec<Placed> = Vec::new();
    let mut cancelled_without_time = 0u64;
    for t in &tasks {
        let cancelled = if t.progress.status == "cancelled" {
            match cancelled_at
                .get(&t.progress.id)
                .copied()
                .or(t.status_changed_at)
            {
                Some(at) => Some(at),
                None => {
                    cancelled_without_time += 1;
                    continue;
                }
            }
        } else {
            None
        };
        placed.push((t.created_at, t.completed_at, cancelled));
    }
    let first = placed.iter().map(|p| p.0).min();
    let points = bucket
        .series(range, first)?
        .into_iter()
        .filter(|b| b.start <= now)
        .map(|b| {
            let as_of = b.end.min(now);
            let partial = b.end > now;
            // A point in time `as_of` sees everything strictly before the
            // bucket end, or up to and including now for the running bucket.
            let seen = |t: DateTime<Utc>| if partial { t <= as_of } else { t < as_of };
            let scope = placed
                .iter()
                .filter(|(created, _, cancelled)| seen(*created) && !cancelled.is_some_and(seen))
                .count() as u64;
            let completed = placed
                .iter()
                .filter(|(_, done, _)| done.is_some_and(seen))
                .count() as u64;
            BurnPoint {
                bucket: b,
                partial,
                scope,
                completed,
                remaining: scope.saturating_sub(completed),
            }
        })
        .collect();
    Ok(BurnChart {
        points,
        unit: "tasks".to_string(),
        cancelled_without_time,
        basis: Measured::computed_with(
            placed.len() as u64,
            Coverage::new(placed.len() as u64, tasks.len() as u64, "tasks"),
        ),
    })
}

/// One row per project of a company, newest first.
pub(crate) async fn project_summaries(
    pool: &SqlitePool,
    company: aai_core::id::CompanyId,
    page: Page,
    now: DateTime<Utc>,
    offset: UtcOffset,
) -> AnalyticsResult<Paged<ProjectSummary>> {
    let mut count = Sql::new("SELECT COUNT(*) AS n FROM projects WHERE company_id = ?");
    count.bind(company.to_string());
    let total = get_u64(&count.fetch_one(pool).await?, "n")?;
    let mut sql = Sql::new("SELECT id FROM projects WHERE company_id = ?");
    sql.bind(company.to_string());
    sql.push("ORDER BY created_at DESC, id LIMIT ? OFFSET ?");
    sql.bind_int(page.limit_i64()).bind_int(page.offset_i64());
    let mut items = Vec::new();
    for r in &sql.fetch_all(pool).await? {
        let id = get_string(r, "id")?;
        let project: ProjectId = id
            .parse()
            .map_err(|_| AnalyticsError::corrupt("projects", format!("id {id:?}")))?;
        let report = project_report(pool, project, now, offset).await?;
        items.push(ProjectSummary {
            project_id: report.project_id,
            name: report.name,
            status: report.status,
            counts: report.counts,
            completion: report.completion,
            cost_to_date_usd: report.usage_to_date.cost_usd,
            risk_status: report.risk.status,
            findings: report.risk.findings.len() as u64,
            top_finding: report.risk.findings.first().map(|f| f.message.clone()),
        });
    }
    Ok(Paged { items, total, page })
}
