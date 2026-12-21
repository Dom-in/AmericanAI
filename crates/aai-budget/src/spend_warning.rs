//! Spend warnings: a money cap's known spend in its current period reached
//! 70% or then 85% of the cap. Each threshold is told once per period: one
//! desktop notification, and one notice in the app until a person closes it.
//!
//! Only recorded costs count. Holds for runs in progress are estimates, so
//! they are left out. When some requests in the period have no recorded
//! cost, the share is a lower bound and the warning says so
//! (`unpriced_requests > 0`). Nothing is estimated or filled in.
//!
//! The warning is worked out from `model_usage` each time it is read;
//! `budget_spend_warnings` only remembers what was already done with it.
//! Warnings change nothing: the cap, the 80% incident and the hard stop work
//! as before.

use crate::authority::{Effect, authorize};
use crate::error::{BudgetError, BudgetResult};
use crate::gate::{BudgetGate, readings};
use crate::model::{Cap, CapId, CapReading, Scope};
use crate::money::{Metric, format_micros};
use crate::period::Span;
use crate::store::{self, parse_id};
use aai_core::id::CompanyId;
use aai_security::Actor;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection};

/// Shares of a money cap, in percent, at which the owner is warned.
pub const SPEND_WARN_PCTS: [u32; 2] = [70, 85];

/// A money cap whose known spend this period reached a warning threshold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpendWarning {
    pub cap: Cap,
    pub span: Span,
    /// The highest of [`SPEND_WARN_PCTS`] reached.
    pub threshold: u32,
    /// Known spend as a whole percentage of the cap, rounded down. A lower
    /// bound when `unpriced_requests > 0`.
    pub known_pct: u32,
    /// Recorded spend this period, in micros of the recorded currency.
    pub spent_micros: i64,
    /// The cap, in the same units.
    pub cap_micros: i64,
    /// Requests this period whose cost was not recorded.
    pub unpriced_requests: u64,
}

impl SpendWarning {
    /// One line for a notification: "The company's monthly money cap is 72%
    /// used (72.00 USD of 100.00 USD)". With unpriced use: "at least 72%",
    /// and it says some use has no known price.
    pub fn message(&self) -> String {
        let unpriced = self.unpriced_requests > 0;
        let who = if self.cap.scope.employee.is_some() {
            "An employee's"
        } else {
            "The company's"
        };
        format!(
            "{who} {} money cap is {}{}% used ({} of {}){}",
            self.cap.period.as_str(),
            if unpriced { "at least " } else { "" },
            self.known_pct,
            format_micros(self.spent_micros),
            format_micros(self.cap_micros),
            if unpriced {
                "; some use has no known price"
            } else {
                ""
            }
        )
    }
}

/// The highest threshold the reading's known spend reached, and the share.
/// `None` for token caps, a zero cap (that is a hard stop, not a warning) or
/// under 70%.
pub(crate) fn reached(reading: &CapReading) -> Option<(u32, u32)> {
    if reading.cap.limit.metric() != Metric::Money || reading.cap_units <= 0 {
        return None;
    }
    let pct = i128::from(reading.recorded.max(0)) * 100 / i128::from(reading.cap_units);
    let pct = u32::try_from(pct).unwrap_or(u32::MAX);
    SPEND_WARN_PCTS
        .iter()
        .rev()
        .find(|t| pct >= **t)
        .map(|t| (*t, pct))
}

/// What was already done for a cap this period: the highest threshold told
/// by notification, and the highest a person closed.
#[derive(Debug, Default, Clone, Copy)]
struct Done {
    notified: u32,
    dismissed: u32,
}

async fn done(conn: &mut SqliteConnection, cap: CapId, span: &Span) -> BudgetResult<Done> {
    let rows = sqlx::query(
        "SELECT threshold, notified_at, dismissed_at FROM budget_spend_warnings
         WHERE cap_id = ? AND period_start = ?",
    )
    .bind(cap.to_string())
    .bind(ts(span.start))
    .fetch_all(&mut *conn)
    .await?;
    let mut d = Done::default();
    for r in &rows {
        let t = u32::try_from(r.try_get::<i64, _>("threshold")?)
            .map_err(|_| BudgetError::Corrupt("negative spend warning threshold".into()))?;
        if r.try_get::<Option<String>, _>("notified_at")?.is_some() {
            d.notified = d.notified.max(t);
        }
        if r.try_get::<Option<String>, _>("dismissed_at")?.is_some() {
            d.dismissed = d.dismissed.max(t);
        }
    }
    Ok(d)
}

/// Every money cap of the company that reached a threshold this period,
/// with what was already done for it.
async fn current(
    gate: &BudgetGate,
    conn: &mut SqliteConnection,
    company: CompanyId,
    now: DateTime<Utc>,
) -> BudgetResult<Vec<(SpendWarning, Done)>> {
    let mut scopes: Vec<Scope> = Vec::new();
    for cap in store::company_caps(conn, company).await? {
        if cap.limit.metric() == Metric::Money && !scopes.contains(&cap.scope) {
            scopes.push(cap.scope);
        }
    }
    let mut out = Vec::new();
    for scope in scopes {
        // `readings` also returns the company's caps for an employee scope:
        // keep each cap once, under its own scope.
        for r in readings(conn, &scope, now, gate.offset, None).await? {
            if r.cap.scope != scope {
                continue;
            }
            let Some((threshold, known_pct)) = reached(&r) else {
                continue;
            };
            let d = done(conn, r.cap.id, &r.span).await?;
            out.push((
                SpendWarning {
                    threshold,
                    known_pct,
                    spent_micros: r.recorded,
                    cap_micros: r.cap_units,
                    unpriced_requests: r.unknown_requests,
                    span: r.span,
                    cap: r.cap,
                },
                d,
            ));
        }
    }
    Ok(out)
}

async fn mark(
    conn: &mut SqliteConnection,
    w: &SpendWarning,
    column: &'static str,
    by: Option<&str>,
    now: DateTime<Utc>,
) -> BudgetResult<()> {
    let sql = match column {
        "notified_at" => {
            "INSERT INTO budget_spend_warnings (cap_id, period_start, threshold, notified_at)
             VALUES (?, ?, ?, ?)
             ON CONFLICT (cap_id, period_start, threshold)
             DO UPDATE SET notified_at = COALESCE(notified_at, excluded.notified_at)"
        }
        _ => {
            "INSERT INTO budget_spend_warnings (cap_id, period_start, threshold, dismissed_at, dismissed_by)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (cap_id, period_start, threshold)
             DO UPDATE SET dismissed_at = COALESCE(dismissed_at, excluded.dismissed_at),
                           dismissed_by = COALESCE(dismissed_by, excluded.dismissed_by)"
        }
    };
    let mut q = sqlx::query(sql)
        .bind(w.cap.id.to_string())
        .bind(ts(w.span.start))
        .bind(i64::from(w.threshold))
        .bind(ts(now));
    if column != "notified_at" {
        q = q.bind(by);
    }
    q.execute(&mut *conn).await?;
    Ok(())
}

impl BudgetGate {
    /// The company's spend warnings this period that nobody closed yet.
    pub async fn spend_warnings(&self, company: CompanyId) -> BudgetResult<Vec<SpendWarning>> {
        let now = self.now();
        let mut conn = self.pool.acquire().await?;
        Ok(current(self, &mut conn, company, now)
            .await?
            .into_iter()
            .filter(|(w, d)| w.threshold > d.dismissed)
            .map(|(w, _)| w)
            .collect())
    }

    /// Spend warnings of every company not yet sent as a notification, marked
    /// as sent. The caller notifies each once; a later call does not return
    /// them again this period, unless the next threshold is reached.
    pub async fn spend_warnings_to_notify(&self) -> BudgetResult<Vec<SpendWarning>> {
        let now = self.now();
        let mut conn = self.pool.acquire().await?;
        let companies: Vec<(String,)> = sqlx::query_as(
            "SELECT DISTINCT company_id FROM budget_caps WHERE metric = 'money' ORDER BY company_id",
        )
        .fetch_all(&mut *conn)
        .await?;
        let mut out = Vec::new();
        for (c,) in companies {
            let company: CompanyId = parse_id("company", &c)?;
            for (w, d) in current(self, &mut conn, company, now).await? {
                // Closed in the app already, or told already: once is enough.
                if w.threshold <= d.notified || w.threshold <= d.dismissed {
                    continue;
                }
                mark(&mut conn, &w, "notified_at", None, now).await?;
                out.push(w);
            }
        }
        Ok(out)
    }

    /// Close the notice for a cap's threshold in the period starting at
    /// `period_start` (and any lower threshold). Needs a signed-in manager,
    /// admin or owner of the company: closing a notice changes no limit.
    pub async fn dismiss_spend_warning(
        &self,
        cap: CapId,
        period_start: DateTime<Utc>,
        threshold: u32,
        actor: &Actor,
    ) -> BudgetResult<()> {
        if !SPEND_WARN_PCTS.contains(&threshold) {
            return Err(BudgetError::Invalid(format!(
                "{threshold}% is not a spend warning threshold"
            )));
        }
        let now = self.now();
        let mut conn = self.pool.acquire().await?;
        let found =
            store::cap_by_id(&mut conn, cap)
                .await?
                .ok_or_else(|| BudgetError::NotFound {
                    entity: "budget cap",
                    id: cap.to_string(),
                })?;
        let approver = authorize(actor, found.scope.company, Effect::Tightens)?;
        let span = found.period.span(period_start, self.offset)?;
        if span.start != period_start {
            return Err(BudgetError::Invalid(
                "that is not the start of one of this cap's periods".into(),
            ));
        }
        let w = SpendWarning {
            cap: found,
            span,
            threshold,
            known_pct: 0,
            spent_micros: 0,
            cap_micros: 0,
            unpriced_requests: 0,
        };
        mark(&mut conn, &w, "dismissed_at", Some(&approver.user_id), now).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::money::{Limit, Money};
    use crate::period::Period;

    fn reading(limit: Limit, cap_units: i64, recorded: i64) -> CapReading {
        let at = Utc::now();
        CapReading {
            cap: Cap {
                id: CapId::new(),
                scope: Scope::company(CompanyId::new()),
                period: Period::Monthly,
                limit,
                updated_at: at,
                updated_by: "owner".into(),
            },
            span: Span { start: at, end: at },
            cap_units,
            recorded,
            unknown_requests: 0,
            held: 1_000_000_000,
            held_unpriced: 0,
        }
    }

    fn money(units: i64, recorded: i64) -> CapReading {
        let amount = Money::usd_cents(10_000).unwrap();
        reading(Limit::Money { amount }, units, recorded)
    }

    #[test]
    fn thresholds_use_recorded_spend_only() {
        // Holds are estimates: a huge hold changes nothing.
        assert_eq!(reached(&money(100, 69)), None);
        assert_eq!(reached(&money(100, 70)), Some((70, 70)));
        assert_eq!(reached(&money(100, 84)), Some((70, 84)));
        assert_eq!(reached(&money(100, 85)), Some((85, 85)));
        assert_eq!(reached(&money(100, 130)), Some((85, 130)));
    }

    #[test]
    fn token_and_zero_caps_never_warn() {
        assert_eq!(
            reached(&reading(Limit::Tokens { tokens: 100 }, 100, 99)),
            None
        );
        assert_eq!(reached(&money(0, 5)), None);
    }
}
