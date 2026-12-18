//! Handover outcomes: what happened to a run after a model handed it over.

use super::*;

/// What became of the work after a handover report was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoverOutcome {
    /// The run reached `completed` after this handover, with no further handover.
    ContinuedToCompletion,
    /// The run ended in `failed` after this handover.
    RunFailed,
    /// Another handover followed in the same run before it ended.
    HandedOverAgain,
    /// The run has not finished.
    StillOpen,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverCounts {
    pub total: u64,
    pub continued_to_completion: u64,
    pub run_failed: u64,
    pub handed_over_again: u64,
    pub still_open: u64,
}

impl HandoverCounts {
    fn add(&mut self, o: HandoverOutcome) {
        self.total += 1;
        match o {
            HandoverOutcome::ContinuedToCompletion => self.continued_to_completion += 1,
            HandoverOutcome::RunFailed => self.run_failed += 1,
            HandoverOutcome::HandedOverAgain => self.handed_over_again += 1,
            HandoverOutcome::StillOpen => self.still_open += 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoverOutcomes {
    pub counts: Measured<HandoverCounts>,
    /// Formula: `continued_to_completion / (continued_to_completion +
    /// run_failed)` over handovers written in the range whose run has ended.
    /// Handovers followed by another handover or whose run is still open are
    /// not decided and are outside the denominator (see coverage).
    pub success_rate: Measured<f64>,
    /// By handover reason type (`usage_limit`, `provider_unavailable`, ...).
    pub by_reason: BTreeMap<String, HandoverCounts>,
}

pub const HANDOVER_DIMENSIONS: [Dimension; 2] = [Dimension::Company, Dimension::Employee];

/// Outcome of a handover written at `at`, given its run. Pure.
pub fn handover_outcome(
    at: DateTime<Utc>,
    next_handover_in_run: Option<DateTime<Utc>>,
    run_status: &str,
    run_finished_at: Option<DateTime<Utc>>,
) -> HandoverOutcome {
    if next_handover_in_run.is_some_and(|n| n > at) {
        return HandoverOutcome::HandedOverAgain;
    }
    match (run_status, run_finished_at) {
        ("completed", Some(f)) if f >= at => HandoverOutcome::ContinuedToCompletion,
        ("failed", _) => HandoverOutcome::RunFailed,
        _ => HandoverOutcome::StillOpen,
    }
}

pub(crate) async fn handover_outcomes(
    pool: &SqlitePool,
    filter: &Filter,
    range: &TimeRange,
) -> AnalyticsResult<HandoverOutcomes> {
    let mut sql = Sql::new(
        "SELECT h.at,
                CASE WHEN json_valid(h.report) THEN json_extract(h.report, '$.reason.type') END AS reason,
                r.status, r.finished_at,
                (SELECT MIN(n.at) FROM handovers n WHERE n.run_id = h.run_id AND n.at > h.at) AS next_at
         FROM handovers h JOIN agent_runs r ON r.id = h.run_id",
    );
    sql.push_bind("WHERE h.at >= ?", range.start_text());
    sql.push_bind("AND h.at < ?", range.end_text());
    if let Some(c) = filter.company {
        sql.push_bind("AND r.company_id = ?", c.to_string());
    }
    if let Some(e) = filter.employee {
        sql.push_bind("AND h.employee_id = ?", e.to_string());
    }
    let rows = sql.fetch_all(pool).await?;
    let mut counts = HandoverCounts::default();
    let mut by_reason: BTreeMap<String, HandoverCounts> = BTreeMap::new();
    for r in &rows {
        let outcome = handover_outcome(
            get_ts(r, "at", "handovers")?,
            get_opt_ts(r, "next_at", "handovers")?,
            &get_string(r, "status")?,
            get_opt_ts(r, "finished_at", "agent_runs")?,
        );
        counts.add(outcome);
        let reason = get_opt_string(r, "reason")?.unwrap_or_else(|| "unrecorded".to_string());
        by_reason.entry(reason).or_default().add(outcome);
    }
    let decided = counts.continued_to_completion + counts.run_failed;
    let coverage = Coverage::new(decided, counts.total, "handovers");
    let success_rate = if counts.total == 0 {
        Measured::unknown_with("no handover was written in this selection", coverage)
    } else if decided == 0 {
        Measured::unknown_with(
            "no run that was handed over in this selection has finished yet",
            coverage,
        )
    } else {
        Measured::computed_with(
            counts.continued_to_completion as f64 / decided as f64,
            coverage,
        )
    };
    let total = counts.total;
    Ok(HandoverOutcomes {
        counts: Measured::computed(counts, total, "handovers"),
        success_rate,
        by_reason,
    })
}
