//! The pure decision: cap readings plus an estimate in, a decision out.

use crate::error::BudgetResult;
use crate::model::{BlockReason, CapReading, IncidentKind, Origin};
use crate::money::{Estimate, Metric};
use chrono::{DateTime, Utc};

/// Share of a cap at which unattended work gets a warning.
pub const WARN_PCT: u32 = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Within,
    Warning,
    HardStop,
    Unpriced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    pub reading: CapReading,
    pub verdict: Verdict,
    /// Usage plus this call's estimate, as a percentage of the cap.
    pub pct: u32,
    /// This call's estimate in the cap's units; `None` when unpriced.
    pub estimate_units: Option<i64>,
}

/// Judge one cap.
pub(crate) fn judge(
    reading: CapReading,
    estimate: &Estimate,
    allow_unpriced: bool,
) -> BudgetResult<Judged> {
    let (estimate_units, unknown) = match reading.cap.limit.metric() {
        Metric::Money => (
            estimate.cost_micros,
            estimate.cost_micros.is_none()
                || reading.unknown_requests > 0
                || reading.held_unpriced > 0,
        ),
        Metric::Tokens => (Some(estimate.tokens_i64()?), reading.unknown_requests > 0),
    };
    let used = reading.used();
    let projected = used.saturating_add(estimate_units.unwrap_or(0));
    let cap = reading.cap_units;
    let pct = percent(projected, cap);
    let verdict = if unknown && !allow_unpriced {
        Verdict::Unpriced
    } else if used >= cap || projected > cap {
        Verdict::HardStop
    } else if pct >= WARN_PCT {
        Verdict::Warning
    } else {
        Verdict::Within
    };
    Ok(Judged {
        reading,
        verdict,
        pct,
        estimate_units,
    })
}

fn percent(projected: i64, cap: i64) -> u32 {
    if cap <= 0 {
        return 100;
    }
    let p = i128::from(projected) * 100 / i128::from(cap);
    u32::try_from(p.max(0)).unwrap_or(u32::MAX)
}

/// What the gate should answer, before incidents are recorded. Incident
/// entries index into the judged caps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Allow,
    Warn {
        pct: u32,
        owner_exempt: bool,
        open: Vec<(usize, IncidentKind)>,
    },
    Block {
        reason: BlockReason,
        resumes_at: Option<DateTime<Utc>>,
        open: Vec<(usize, IncidentKind)>,
    },
}

pub(crate) fn decide(judged: &[Judged], origin: Origin) -> Outcome {
    let max_pct = judged.iter().map(|j| j.pct).max().unwrap_or(0);
    let blocking: Vec<usize> = (0..judged.len())
        .filter(|&i| matches!(judged[i].verdict, Verdict::HardStop | Verdict::Unpriced))
        .collect();
    let warning: Vec<usize> = (0..judged.len())
        .filter(|&i| judged[i].verdict == Verdict::Warning)
        .collect();

    if origin == Origin::Owner {
        return if blocking.is_empty() && warning.is_empty() {
            Outcome::Allow
        } else {
            Outcome::Warn {
                pct: max_pct,
                owner_exempt: !blocking.is_empty(),
                open: Vec::new(),
            }
        };
    }

    if !blocking.is_empty() {
        // The block lasts as long as its longest cause; unpriced has no end
        // date, so it wins.
        let primary = blocking
            .iter()
            .copied()
            .max_by_key(|&i| match judged[i].verdict {
                Verdict::Unpriced => (1, judged[i].reading.span.end),
                _ => (0, judged[i].reading.span.end),
            })
            .unwrap_or(blocking[0]);
        let resumes_at = if blocking
            .iter()
            .any(|&i| judged[i].verdict == Verdict::Unpriced)
        {
            None
        } else {
            Some(judged[primary].reading.span.end)
        };
        let open = blocking
            .iter()
            .map(|&i| (i, incident_kind(judged[i].verdict)))
            .collect();
        return Outcome::Block {
            reason: reason(&judged[primary]),
            resumes_at,
            open,
        };
    }

    if !warning.is_empty() {
        return Outcome::Warn {
            pct: max_pct,
            owner_exempt: false,
            open: warning
                .iter()
                .map(|&i| (i, IncidentKind::Warning))
                .collect(),
        };
    }
    Outcome::Allow
}

fn incident_kind(v: Verdict) -> IncidentKind {
    match v {
        Verdict::Unpriced => IncidentKind::Unpriced,
        Verdict::Warning => IncidentKind::Warning,
        Verdict::HardStop | Verdict::Within => IncidentKind::HardStop,
    }
}

fn reason(j: &Judged) -> BlockReason {
    let cap = &j.reading.cap;
    match j.verdict {
        Verdict::Unpriced => BlockReason::UnpricedUsage {
            cap_id: cap.id,
            scope: cap.scope,
            period: cap.period,
        },
        _ => BlockReason::CapReached {
            cap_id: cap.id,
            scope: cap.scope,
            period: cap.period,
            metric: cap.limit.metric(),
            cap_units: j.reading.cap_units,
            used_units: j.reading.used(),
            estimate_units: j.estimate_units,
        },
    }
}

#[cfg(test)]
mod tests;
