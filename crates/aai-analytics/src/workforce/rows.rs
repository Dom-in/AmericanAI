//! Turning a group's accumulator into a finished workforce row.

use super::*;

pub(super) fn distribution(samples: Vec<f64>, of: u64, what: &str) -> Measured<Distribution> {
    let coverage = Coverage::new(samples.len() as u64, of, "completed tasks");
    match Distribution::from_samples(samples) {
        Some(d) => Measured::computed_with(d, coverage),
        None if of == 0 => {
            Measured::unknown_with("no tasks were completed in this selection", coverage)
        }
        None => Measured::unknown_with(
            format!("{what} was not recorded for any of the {of} completed task(s)"),
            coverage,
        ),
    }
}

pub(super) const HISTORY_NOTE: &str =
    "from task_status_history; tasks created before status history existed have no rows";

pub(super) fn finalize(key: GroupKey, a: Acc) -> WorkforceRow {
    let history_cov =
        || Coverage::complete(a.history_rows, "status changes").with_note(HISTORY_NOTE);
    let tasks = TaskOutcomes {
        completed: Measured::count(a.completed, "tasks"),
        failures: Measured::computed_with(a.failures, history_cov()),
        in_review_now: Measured::computed(a.in_review_now, a.tasks_seen, "tasks"),
        failed_now: Measured::computed(a.failed_now, a.tasks_seen, "tasks"),
        cycle_time_seconds: distribution(a.cycle, a.completed, "the start time (tasks.started_at)"),
        lead_time_seconds: distribution(a.lead, a.completed, "the completion time"),
    };
    let review_cov = {
        let c = Coverage::new(a.reviewed, a.completed, "completed tasks");
        if a.completed_incomplete_history > 0 {
            c.with_note(format!(
                "{} completed task(s) have an incomplete status history",
                a.completed_incomplete_history
            ))
        } else {
            c
        }
    };
    let first_time_acceptance_rate = if a.reviewed == 0 {
        Measured::unknown_with(
            "no task completed in this selection went through reviewing or testing",
            review_cov,
        )
    } else {
        Measured::computed_with(a.first_time as f64 / a.reviewed as f64, review_cov)
    };
    let review = ReviewFigures {
        first_time_acceptance_rate,
        rework_transitions: Measured::computed_with(a.reworks, history_cov()),
    };
    let blocked_task_seconds = if a.history_rows == 0 {
        Measured::unknown_with(
            "no status history is recorded for the tasks in this selection",
            Coverage::none("status changes"),
        )
    } else {
        Measured::computed_with(a.blocked_seconds, history_cov())
    };
    let blockers = BlockerFigures {
        tasks_blocked: Measured::computed_with(a.blocks, history_cov()),
        blockers_raised: Measured::computed_with(
            a.blockers_raised,
            Coverage::complete(a.blockers_raised, "recorded events").with_note(EVENT_LOG_NOTE),
        ),
        blocked_task_seconds,
    };
    let agent_status_seconds = if a.status_events == 0 {
        Measured::unknown_with(
            "no agent status change was recorded for runs overlapping this range",
            Coverage::none("recorded events"),
        )
    } else {
        Measured::computed_with(
            a.status_seconds,
            Coverage::complete(a.status_events, "recorded events").with_note(
                "time before a run's first recorded status is not attributed, and application \
                 downtime is not recorded, so it counts towards the status a run was left in",
            ),
        )
    };
    let cost_cov = Coverage::new(a.cost_tasks_full, a.completed, "completed tasks");
    let cost_per_completed_task = if a.completed == 0 {
        Measured::unknown_with("no tasks were completed in this selection", cost_cov)
    } else if a.cost_tasks_with_usage == 0 {
        Measured::unknown_with(
            "no model usage is recorded against the completed tasks",
            cost_cov,
        )
    } else if a.cost_known_requests == 0 {
        Measured::unknown_with(
            "no request made for the completed tasks has a recorded cost",
            cost_cov,
        )
    } else {
        let mut m = Measured::computed_with(a.cost_sum / a.cost_tasks_with_usage as f64, cost_cov);
        m.lower_bound = a.cost_any_missing;
        m
    };
    WorkforceRow {
        key,
        employees: a.employees,
        tasks,
        review,
        blockers,
        agent: Measured::computed(a.agent, a.agent_records, "runtime records"),
        agent_status_seconds,
        cost_per_completed_task,
        workload_now: Measured::computed(a.workload, a.tasks_seen, "tasks"),
    }
}
