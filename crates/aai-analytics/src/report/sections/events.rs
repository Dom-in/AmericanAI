//! The activity, incidents and reliability sections.

use super::*;

pub(super) async fn activity(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::Activity);
    b.ignored(ctx.filter, &ACTIVITY_DIMENSIONS, "the activity log");
    let a = ctx
        .svc
        .activity_series(ctx.filter, ctx.range, ctx.bucket)
        .await?;
    b.say(format!(
        "{} event(s) of {} kind(s) were recorded.",
        a.total.value.unwrap_or(0),
        a.totals_by_kind.len()
    ));
    let mut t = Table::new("by_kind", "Events by kind", &["event_kind", "count"]);
    let mut kinds: Vec<(&String, &u64)> = a.totals_by_kind.iter().collect();
    kinds.sort_by(|x, y| y.1.cmp(x.1).then_with(|| x.0.cmp(y.0)));
    for (kind, n) in kinds {
        t.push(vec![Cell::text(kind.clone()), Cell::count(*n)]);
    }
    b.tables.push(t);
    let mut t = Table::new("over_time", "Events over time", &["bucket", "events"]);
    for p in &a.points {
        t.push(vec![Cell::text(p.bucket.key.clone()), Cell::count(p.total)]);
    }
    b.tables.push(t);
    b.basis("Events", &a.total);
    if ctx.filter.company.is_some() || ctx.filter.employee.is_some() {
        b.note(
            "With a company or employee filter only events that carry that id are counted; \
             account, model-request and emergency-stop events carry neither.",
        );
    }
    b.finish(&a)
}

pub(super) async fn incidents(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::Incidents);
    b.ignored(ctx.filter, &ACTIVITY_DIMENSIONS, "the incident list");
    let list = ctx
        .svc
        .incidents(ctx.filter, ctx.range, Page::first(TABLE_LIMIT))
        .await?;
    if list.page.total == 0 {
        b.say("No incident was recorded in the period.");
    } else {
        let parts: Vec<String> = list
            .by_kind
            .iter()
            .map(|(k, n)| format!("{n} x {}", k.label()))
            .collect();
        b.say(format!(
            "{} incident(s) were recorded: {}.",
            list.page.total,
            parts.join(", ")
        ));
    }
    let mut t = Table::new(
        "incidents",
        "Incidents, newest first",
        &[
            "at",
            "kind",
            "summary",
            "detail",
            "employee_id",
            "task_id",
            "account_id",
        ],
    );
    for i in &list.page.items {
        t.push(vec![
            Cell::Time(i.at),
            Cell::text(i.kind.label()),
            Cell::text(i.summary.clone()),
            Cell::opt_text(i.detail.clone()),
            Cell::opt_text(i.employee_id.clone()),
            Cell::opt_text(i.task_id.clone()),
            Cell::opt_text(i.account_id.clone()),
        ]);
    }
    b.tables.push(t);
    if list.page.total > list.page.items.len() as u64 {
        b.note(format!(
            "Showing the {} most recent of {} incidents.",
            list.page.items.len(),
            list.page.total
        ));
    }
    b.note(
        "Incidents are: agent runs that failed, emergency stops, runs recovered after an \
         interruption, tool executions whose outcome was never confirmed, tasks that moved to \
         failed, accounts that became unavailable, and failed workflows. Emergency stops and \
         account outages are listed whatever the company filter.",
    );
    b.finish(&list)
}

pub(super) async fn reliability(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::Reliability);
    b.ignored(ctx.filter, &RECOVERY_DIMENSIONS, "provider recovery times");
    b.ignored(ctx.filter, &HANDOVER_DIMENSIONS, "handover outcomes");
    let rec = ctx.svc.recovery(ctx.filter, ctx.range).await?;
    let hand = ctx.svc.handover_outcomes(ctx.filter, ctx.range).await?;

    let episodes = rec.episodes.value.unwrap_or(0);
    match (&rec.time_to_recovery_seconds.value, episodes) {
        (_, 0) => b.say("No provider failure episode began in the period."),
        (Some(d), n) => b.say(format!(
            "{n} provider failure episode(s) began in the period; {} recovered, with a mean time \
             to recovery of {} (median {}, longest {}).",
            d.count,
            format_duration(d.mean),
            format_duration(d.p50),
            format_duration(d.max)
        )),
        (None, n) => b.say(format!(
            "{n} provider failure episode(s) began in the period and none has a recorded recovery yet."
        )),
    }
    let counts = hand.counts.value.clone().unwrap_or_default();
    match (counts.total, hand.success_rate.value) {
        (0, _) => b.say("No handover report was written in the period."),
        (n, Some(rate)) => b.say(format!(
            "{n} handover(s) were written; of the {} whose run has ended, {} continued to completion ({}).",
            counts.continued_to_completion + counts.run_failed,
            counts.continued_to_completion,
            format_percent(rate)
        )),
        (n, None) => b.say(format!(
            "{n} handover(s) were written; none of the runs involved has ended yet."
        )),
    }

    let mut t = Table::new(
        "failure_episodes",
        "Provider failure episodes, newest first",
        &[
            "account_id",
            "started",
            "recovered",
            "time_to_recovery",
            "worst_status",
            "error_kind",
        ],
    );
    for ep in rec.list.iter().take(TABLE_LIMIT as usize) {
        t.push(vec![
            Cell::text(ep.account_id.clone()),
            Cell::Time(ep.started_at),
            Cell::time(ep.recovered_at),
            Cell::duration(
                ep.recovered_at
                    .map(|r| crate::range::seconds_between(ep.started_at, r)),
            ),
            Cell::text(ep.worst_status.clone()),
            Cell::opt_text(ep.error_kind.clone()),
        ]);
    }
    b.tables.push(t);

    let mut t = Table::new(
        "handovers",
        "Handover outcomes by reason",
        &[
            "reason",
            "handovers",
            "continued_to_completion",
            "run_failed",
            "handed_over_again",
            "still_open",
        ],
    );
    for (reason, c) in &hand.by_reason {
        t.push(vec![
            Cell::text(reason.clone()),
            Cell::count(c.total),
            Cell::count(c.continued_to_completion),
            Cell::count(c.run_failed),
            Cell::count(c.handed_over_again),
            Cell::count(c.still_open),
        ]);
    }
    b.tables.push(t);

    b.basis("Time to recovery", &rec.time_to_recovery_seconds);
    b.basis("Handover success rate", &hand.success_rate);
    b.note(
        "A failure episode runs from an account's first recorded change to degraded or \
         unavailable until its next recorded change to healthy.",
    );
    b.note(
        "Handover success = handovers whose run later completed / handovers whose run ended; a \
         handover followed by another handover, or whose run is still open, is not decided.",
    );

    #[derive(Serialize)]
    struct Data<'a> {
        recovery: &'a crate::activity::RecoveryStats,
        handovers: &'a crate::activity::HandoverOutcomes,
    }
    b.finish(&Data {
        recovery: &rec,
        handovers: &hand,
    })
}
