//! The model reliability section.

use super::*;

pub(super) fn dist_cell(
    d: &Measured<Distribution>,
    pick: impl Fn(&Distribution) -> f64,
) -> Option<f64> {
    d.value.as_ref().map(pick)
}

pub(super) async fn model_reliability(ctx: &Ctx<'_>) -> AnalyticsResult<ReportSection> {
    let mut b = Builder::new(SectionKind::ModelReliability);
    let accounts = ctx.svc.account_resources(ctx.filter, ctx.range).await?;
    let errors = ctx.svc.error_breakdown(ctx.filter, ctx.range).await?;
    let latency = ctx.svc.latency(ctx.filter, ctx.range).await?;
    let switches = ctx.svc.switches(ctx.filter, ctx.range).await?;
    let quality = ctx.svc.model_quality(ctx.filter).await?;
    b.ignored(
        ctx.filter,
        &SWITCH_DIMENSIONS,
        "fallbacks and model switches",
    );
    b.ignored(ctx.filter, &QUALITY_DIMENSIONS, "router statistics");

    match (errors.requests.value.unwrap_or(0), errors.error_rate.value) {
        (0, _) | (_, None) => b.say("No model requests were recorded in this selection."),
        (n, Some(rate)) => b.say(format!(
            "{} of {n} request(s) failed ({}).",
            errors.failed.value.unwrap_or(0),
            format_percent(rate)
        )),
    }
    match &latency.value {
        Some(d) => b.say(format!(
            "Latency of successful requests: median {:.0} ms, 95th percentile {:.0} ms, 99th percentile {:.0} ms ({} requests).",
            d.p50, d.p95, d.p99, d.count
        )),
        None => b.say("Latency: unknown - no successful request was recorded."),
    }
    b.say(format!(
        "{} fallback(s) and {} model switch(es) were recorded.",
        switches.fallbacks.value.unwrap_or(0),
        switches.model_switches.value.unwrap_or(0)
    ));

    let mut t = Table::new(
        "accounts",
        "Accounts",
        &[
            "account",
            "provider",
            "health_now",
            "usable_now",
            "requests",
            "error_rate",
            "latency_p50_ms",
            "latency_p95_ms",
            "latency_p99_ms",
            "time_unavailable",
            "unavailable_is_lower_bound",
            "cooldowns",
            "rate_limited_requests",
            "quota_exhausted_requests",
            "provider_quota_remaining",
        ],
    );
    for a in &accounts {
        t.push(vec![
            Cell::text(a.display_name.clone()),
            Cell::text(a.provider.clone()),
            Cell::text(a.health.status.clone()),
            Cell::Bool(a.health.usable_now),
            Cell::measured_count(&a.usage.requests),
            Cell::percent(&a.usage.error_rate),
            Cell::number(dist_cell(&a.latency_ms, |d| d.p50)),
            Cell::number(dist_cell(&a.latency_ms, |d| d.p95)),
            Cell::number(dist_cell(&a.latency_ms, |d| d.p99)),
            Cell::duration(a.availability.unavailable_seconds.value),
            Cell::Bool(a.availability.unavailable_seconds.lower_bound),
            Cell::measured_count(&a.availability.cooldowns),
            Cell::measured_count(&a.limits.rate_limited_requests),
            Cell::measured_count(&a.limits.quota_exhausted_requests),
            Cell::Unknown,
        ]);
        b.basis(
            &format!("Time unavailable, \"{}\"", a.display_name),
            &a.availability.unavailable_seconds,
        );
    }
    b.tables.push(t);

    let mut t = Table::new(
        "errors",
        "Failures by recorded error kind",
        &[
            "error_kind",
            "failure_class",
            "count",
            "share_of_requests",
            "last_seen",
        ],
    );
    for e in &errors.by_kind {
        t.push(vec![
            Cell::text(
                e.kind
                    .clone()
                    .unwrap_or_else(|| "(none recorded)".to_string()),
            ),
            Cell::text(e.class.label()),
            Cell::count(e.count),
            Cell::percent(&e.rate),
            Cell::time(e.last_at),
        ]);
    }
    b.tables.push(t);

    let mut t = Table::new(
        "switches",
        "Fallbacks and model switches by reason",
        &["kind", "reason", "count"],
    );
    for r in &switches.by_reason {
        t.push(vec![
            Cell::text(match r.kind {
                SwitchKind::Fallback => "fallback",
                SwitchKind::ModelSwitch => "model switch",
            }),
            Cell::text(
                r.reason
                    .clone()
                    .unwrap_or_else(|| "(none recorded)".to_string()),
            ),
            Cell::count(r.count),
        ]);
    }
    b.tables.push(t);

    let mut t = Table::new(
        "router_stats",
        "Router statistics per model and kind of work (all time, not limited to the period)",
        &[
            "account_id",
            "model",
            "task_kind",
            "requests",
            "success_rate",
            "mean_latency_ms",
            "verification_pass_rate",
            "known_cost_usd_lower_bound",
        ],
    );
    for q in quality.iter().take(TABLE_LIMIT as usize) {
        t.push(vec![
            Cell::text(q.account_id.clone()),
            Cell::text(q.model_id.clone()),
            Cell::text(q.task_kind.clone()),
            Cell::measured_count(&q.requests),
            Cell::percent(&q.success_rate),
            Cell::number(q.mean_latency_ms.value),
            Cell::percent(&q.verification_pass_rate),
            Cell::money(&q.known_cost_usd),
        ]);
    }
    b.tables.push(t);

    b.basis("Error rate", &errors.error_rate);
    b.basis("Latency", &latency);
    b.basis("Fallbacks", &switches.fallbacks);
    if switches.excluded_unattributed > 0 {
        b.note(format!(
            "{} fallback/switch event(s) carry no employee and could not be matched to the \
             company, department or employee filter.",
            switches.excluded_unattributed
        ));
    }
    b.note(
        "Latency percentiles use the nearest-rank method over successful requests: each is a \
         duration that was actually recorded.",
    );
    b.note(format!(
        "Provider limits and remaining quota: unknown - {LIMITS_UNKNOWN_REASON}."
    ));
    for gap in recording_gaps() {
        b.note(format!(
            "To make provider limits known, the gateway would need to record: {gap}."
        ));
    }

    #[derive(Serialize)]
    struct Data<'a> {
        accounts: &'a [crate::resources::AccountResources],
        errors: &'a crate::resources::usage::ErrorBreakdown,
        latency_ms: &'a Measured<Distribution>,
        switches: &'a crate::resources::SwitchSummary,
        router_stats: &'a [crate::resources::ModelQuality],
    }
    b.finish(&Data {
        accounts: &accounts,
        errors: &errors,
        latency_ms: &latency,
        switches: &switches,
        router_stats: &quality,
    })
}
