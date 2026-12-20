//! [`BudgetGate`]: the check before every model call, reservations for runs in
//! progress, and settling them.

use crate::error::{BudgetError, BudgetResult};
use crate::evaluate::{Outcome, decide, judge};
use crate::model::{CapReading, Decision, Origin, ReservationId, Scope};
use crate::money::{Estimate, Metric};
use crate::reservations::{self, NewReservation, Reservation, Settlement};
use crate::spend::{self, Held, Recorded};
use crate::{check_in, incidents, store};
use aai_core::id::{CompanyId, EmployeeId, TaskId};
use chrono::{DateTime, Duration, FixedOffset, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};
use std::collections::HashMap;
use std::sync::Arc;

/// The longest a reservation may last. A longer one is refused, so a buggy
/// or hostile caller cannot hold budget for ever.
pub const MAX_RESERVATION_TTL_HOURS: i64 = 24;

/// Source of "now"; injectable for tests.
pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

/// Enforces company and employee caps. Cheap to clone.
#[derive(Clone)]
pub struct BudgetGate {
    pub(crate) pool: SqlitePool,
    pub(crate) offset: FixedOffset,
    clock: Clock,
}

/// A request to hold budget for a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReserveRequest {
    pub company: CompanyId,
    pub employee: Option<EmployeeId>,
    /// Give the run's task so the hold shrinks as its usage is recorded.
    pub task: Option<TaskId>,
    pub origin: Origin,
    /// What the whole run is expected to cost.
    pub estimate: Estimate,
    /// How long the hold lasts if the run never settles (a crash). At most
    /// [`MAX_RESERVATION_TTL_HOURS`].
    pub ttl: Duration,
}

/// The answer to [`BudgetGate::reserve`]. No reservation is made when blocked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reserved {
    pub decision: Decision,
    pub reservation: Option<ReservationId>,
}

impl BudgetGate {
    /// `offset` is the owner's UTC offset; days and months start at local midnight.
    pub fn new(pool: SqlitePool, offset: FixedOffset) -> Self {
        Self {
            pool,
            offset,
            clock: Arc::new(Utc::now),
        }
    }

    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    /// Call before every model call. Unattended work over a cap is blocked and
    /// an incident is recorded; the owner's own chat is only ever warned.
    pub async fn check(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
        origin: Origin,
        estimate: Estimate,
    ) -> BudgetResult<Decision> {
        self.check_task(company, employee, None, origin, estimate)
            .await
    }

    /// [`Self::check`] for a call made for `task`: unattended work also stops
    /// at the task's spend check-in (see `check_in.rs`).
    pub async fn check_task(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
        task: Option<TaskId>,
        origin: Origin,
        estimate: Estimate,
    ) -> BudgetResult<Decision> {
        estimate.validate()?;
        let scope = Scope { company, employee };
        let now = self.now();
        let mut conn = self.pool.acquire().await?;
        store::check_scope(&mut conn, &scope).await?;
        if let Some(held) = hold_for_check_in(&mut conn, task, origin, now).await? {
            return Ok(held);
        }
        self.decide_on(&mut conn, &scope, origin, &estimate, None, now)
            .await
    }

    /// Check one model call of a run that holds `reservation`: the run's own
    /// hold is left out, so the call is not counted twice.
    pub async fn check_within(
        &self,
        reservation: ReservationId,
        estimate: Estimate,
    ) -> BudgetResult<Decision> {
        estimate.validate()?;
        let now = self.now();
        let mut conn = self.pool.acquire().await?;
        let r = reservations::get(&mut conn, reservation).await?;
        if r.settled_at.is_some() {
            return Err(BudgetError::Conflict(format!(
                "budget reservation {reservation} is already settled; reserve again for a new run"
            )));
        }
        if let Some(held) = hold_for_check_in(&mut conn, r.task, r.origin, now).await? {
            return Ok(held);
        }
        self.decide_on(&mut conn, &r.scope, r.origin, &estimate, Some(r.id), now)
            .await
    }

    /// Check and hold budget for a run, atomically: two runs reserving at once
    /// cannot both take the last of a cap.
    pub async fn reserve(&self, req: ReserveRequest) -> BudgetResult<Reserved> {
        req.estimate.validate()?;
        if req.ttl <= Duration::zero() {
            return Err(BudgetError::Invalid(
                "a reservation must last for some time (ttl > 0)".into(),
            ));
        }
        if req.ttl > Duration::hours(MAX_RESERVATION_TTL_HOURS) {
            return Err(BudgetError::Invalid(format!(
                "a reservation may last at most {MAX_RESERVATION_TTL_HOURS} hours; \
                 a longer run should settle and reserve again"
            )));
        }
        let scope = Scope {
            company: req.company,
            employee: req.employee,
        };
        let now = self.now();
        let expires_at = now
            .checked_add_signed(req.ttl)
            .ok_or_else(|| BudgetError::Invalid("reservation ttl is too long".into()))?;
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        store::check_scope(&mut tx, &scope).await?;
        let decision = match hold_for_check_in(&mut tx, req.task, req.origin, now).await? {
            Some(held) => held,
            None => {
                self.decide_on(&mut tx, &scope, req.origin, &req.estimate, None, now)
                    .await?
            }
        };
        let reservation = if decision.is_blocked() {
            None
        } else {
            let new = NewReservation {
                scope,
                task: req.task,
                origin: req.origin,
                estimate: req.estimate,
                now,
                expires_at,
            };
            Some(reservations::insert(&mut tx, &new).await?)
        };
        tx.commit().await?;
        Ok(Reserved {
            decision,
            reservation,
        })
    }

    /// Close a reservation with the run's real figures. The spend that counts
    /// against caps is always what the gateway recorded in `model_usage`; the
    /// figures here are kept to compare estimates with outcomes.
    pub async fn settle(&self, id: ReservationId, actual: Estimate) -> BudgetResult<Settlement> {
        actual.validate()?;
        let now = self.now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        // Read first so "never existed" (not found) is told apart from
        // "already settled" (conflict).
        reservations::get(&mut tx, id).await?;
        reservations::settle(&mut tx, id, &actual, now).await?;
        let reservation = reservations::get(&mut tx, id).await?;
        tx.commit().await?;
        let est = &reservation.estimate;
        let overran = actual.tokens > est.tokens
            || matches!((actual.cost_micros, est.cost_micros), (Some(a), Some(e)) if a > e);
        Ok(Settlement {
            reservation,
            overran,
        })
    }

    /// A reservation, settled or not.
    pub async fn reservation(&self, id: ReservationId) -> BudgetResult<Reservation> {
        let mut conn = self.pool.acquire().await?;
        reservations::get(&mut conn, id).await
    }

    /// Every cap that applies to the scope with its usage this period, for display.
    pub async fn status(
        &self,
        company: CompanyId,
        employee: Option<EmployeeId>,
    ) -> BudgetResult<Vec<CapReading>> {
        let scope = Scope { company, employee };
        let now = self.now();
        let mut conn = self.pool.acquire().await?;
        store::check_scope(&mut conn, &scope).await?;
        readings(&mut conn, &scope, now, self.offset, None).await
    }

    async fn decide_on(
        &self,
        conn: &mut SqliteConnection,
        scope: &Scope,
        origin: Origin,
        estimate: &Estimate,
        exclude: Option<ReservationId>,
        now: DateTime<Utc>,
    ) -> BudgetResult<Decision> {
        let caps = readings(conn, scope, now, self.offset, exclude).await?;
        if caps.is_empty() {
            return Ok(Decision::Allow);
        }
        let allow_unpriced = store::allow_unpriced(conn, scope.company).await?;
        let judged = caps
            .into_iter()
            .map(|r| judge(r, estimate, allow_unpriced))
            .collect::<BudgetResult<Vec<_>>>()?;
        Ok(match decide(&judged, origin) {
            Outcome::Allow => Decision::Allow,
            Outcome::Warn {
                pct,
                owner_exempt,
                open,
            } => {
                let mut refs = Vec::with_capacity(open.len());
                for (i, kind) in open {
                    refs.push(incidents::open(conn, &judged[i].reading, kind, now).await?);
                }
                Decision::Warn {
                    pct,
                    owner_exempt,
                    incidents: refs,
                }
            }
            Outcome::Block {
                reason,
                resumes_at,
                open,
            } => {
                let mut refs = Vec::with_capacity(open.len());
                for (i, kind) in open {
                    refs.push(incidents::open(conn, &judged[i].reading, kind, now).await?);
                }
                Decision::Block {
                    reason,
                    resumes_at,
                    incidents: refs,
                }
            }
        })
    }
}

/// The block for a task that waits on its spend check-in, if it does. Asked
/// before the caps are judged, so a held call opens no budget incident.
async fn hold_for_check_in(
    conn: &mut SqliteConnection,
    task: Option<TaskId>,
    origin: Origin,
    now: DateTime<Utc>,
) -> BudgetResult<Option<Decision>> {
    let (Some(task), Origin::Unattended) = (task, origin) else {
        return Ok(None);
    };
    Ok(check_in::hold(conn, task, now)
        .await?
        .map(|reason| Decision::Block {
            reason,
            resumes_at: None,
            incidents: Vec::new(),
        }))
}

/// Read every cap that applies to `scope`, with usage in its current period.
pub(crate) async fn readings(
    conn: &mut SqliteConnection,
    scope: &Scope,
    now: DateTime<Utc>,
    offset: FixedOffset,
    exclude: Option<ReservationId>,
) -> BudgetResult<Vec<CapReading>> {
    let caps = store::caps_for(conn, scope).await?;
    let mut recorded_cache: HashMap<(Scope, DateTime<Utc>), Recorded> = HashMap::new();
    let mut held_cache: HashMap<Scope, Held> = HashMap::new();
    let mut out = Vec::with_capacity(caps.len());
    for cap in caps {
        let span = cap.period.span(now, offset)?;
        let key = (cap.scope, span.start);
        let rec = match recorded_cache.get(&key) {
            Some(r) => *r,
            None => {
                let r = spend::recorded(conn, &cap.scope, &span).await?;
                recorded_cache.insert(key, r);
                r
            }
        };
        let held = match held_cache.get(&cap.scope) {
            Some(h) => *h,
            None => {
                let h = spend::held(conn, &cap.scope, now, exclude).await?;
                held_cache.insert(cap.scope, h);
                h
            }
        };
        let cap_units = cap.limit.units()?;
        let reading = match cap.limit.metric() {
            Metric::Money => CapReading {
                cap_units,
                recorded: rec.cost_micros,
                unknown_requests: rec.unpriced,
                held: held.cost_micros,
                held_unpriced: held.unpriced,
                span,
                cap,
            },
            Metric::Tokens => CapReading {
                cap_units,
                recorded: rec.tokens,
                unknown_requests: rec.untokened,
                held: held.tokens,
                held_unpriced: 0,
                span,
                cap,
            },
        };
        out.push(reading);
    }
    Ok(out)
}
