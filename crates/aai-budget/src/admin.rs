//! The owner's side of budgets: setting caps, the unpriced setting, and
//! resolving incidents. Every change needs a verified human (see
//! `authority.rs` for the roles) and returns the data for one audit log
//! entry, which the caller writes.

use crate::authority::{Approver, Effect, authorize};
use crate::error::{BudgetError, BudgetResult};
use crate::gate::BudgetGate;
use crate::model::{AuditData, Cap, Incident, IncidentId, IncidentKind, Resolution, Scope};
use crate::money::{Limit, Metric, format_units};
use crate::period::Period;
use crate::spend;
use crate::{incidents, store};
use aai_core::id::CompanyId;
use aai_security::Actor;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use sqlx::SqliteConnection;

/// A cap that was set, with what it replaced.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CapChange {
    pub cap: Cap,
    pub previous: Option<Cap>,
    pub audit: AuditData,
}

/// A cap that was removed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CapRemoval {
    pub removed: Cap,
    pub audit: AuditData,
}

/// A resolved incident, the cap it raised (if any) and the audit entry.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Resolved {
    pub incident: Incident,
    pub raised_cap: Option<Cap>,
    pub audit: AuditData,
}

impl BudgetGate {
    /// Set a cap. Refused when it is below what the scope has already spent
    /// this period (recorded usage; unpriced requests count as nothing known).
    /// A new or lower cap needs a manager or above; a higher one, the owner.
    pub async fn set_cap(
        &self,
        scope: Scope,
        period: Period,
        limit: Limit,
        actor: &Actor,
    ) -> BudgetResult<CapChange> {
        let mut approver = authorize(actor, scope.company, Effect::Tightens)?;
        let units = limit.units()?;
        let now = self.now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        store::check_scope(&mut tx, &scope).await?;
        let spent = recorded_units(&mut tx, &scope, period, limit.metric(), now, self).await?;
        if units < spent {
            return Err(BudgetError::CapBelowSpend {
                requested: limit.to_string(),
                spent: format_units(limit.metric(), spent),
            });
        }
        let previous = store::find_cap(&mut tx, &scope, period, limit.metric()).await?;
        if let Some(p) = &previous
            && units > p.limit.units()?
        {
            approver = authorize(actor, scope.company, Effect::Loosens)?;
        }
        let cap =
            store::upsert_cap(&mut tx, &scope, period, &limit, &approver.user_id, now).await?;
        tx.commit().await?;
        let audit = audit(
            "budget.cap.set",
            "budget_cap",
            cap.id.to_string(),
            &scope,
            &approver,
            now,
            format!("Set the {} cap to {}", period.as_str(), limit),
            json!({
                "period": period, "limit": limit,
                "previous": previous.as_ref().map(|p| &p.limit),
                "spent_units": spent,
            }),
        );
        Ok(CapChange {
            cap,
            previous,
            audit,
        })
    }

    /// Remove a cap. Owner only: it lets more be spent.
    pub async fn remove_cap(
        &self,
        scope: Scope,
        period: Period,
        metric: Metric,
        actor: &Actor,
    ) -> BudgetResult<CapRemoval> {
        let approver = authorize(actor, scope.company, Effect::Loosens)?;
        let now = self.now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let removed = store::find_cap(&mut tx, &scope, period, metric)
            .await?
            .ok_or_else(|| {
                BudgetError::not_found(
                    "budget cap",
                    format!("{} {} cap", period.as_str(), metric.as_str()),
                )
            })?;
        store::delete_cap(&mut tx, removed.id).await?;
        tx.commit().await?;
        let audit = audit(
            "budget.cap.remove",
            "budget_cap",
            removed.id.to_string(),
            &scope,
            &approver,
            now,
            format!("Removed the {} cap of {}", period.as_str(), removed.limit),
            json!({ "period": period, "limit": removed.limit }),
        );
        Ok(CapRemoval { removed, audit })
    }

    /// Every cap of a company: its own, then each employee's.
    pub async fn caps(&self, company: CompanyId) -> BudgetResult<Vec<Cap>> {
        let mut conn = self.pool.acquire().await?;
        store::company_caps(&mut conn, company).await
    }

    /// Whether unpriced usage may continue under a money cap. Default: no.
    pub async fn allow_unpriced(&self, company: CompanyId) -> BudgetResult<bool> {
        let mut conn = self.pool.acquire().await?;
        store::allow_unpriced(&mut conn, company).await
    }

    /// Allowing unpriced usage is owner only; blocking it needs a manager.
    pub async fn set_allow_unpriced(
        &self,
        company: CompanyId,
        allow: bool,
        actor: &Actor,
    ) -> BudgetResult<AuditData> {
        let effect = if allow {
            Effect::Loosens
        } else {
            Effect::Tightens
        };
        let approver = authorize(actor, company, effect)?;
        let now = self.now();
        let scope = Scope::company(company);
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        store::check_scope(&mut tx, &scope).await?;
        let before = store::allow_unpriced(&mut tx, company).await?;
        store::set_allow_unpriced(&mut tx, company, allow, &approver.user_id, now).await?;
        tx.commit().await?;
        Ok(audit(
            "budget.unpriced.set",
            "company",
            company.to_string(),
            &scope,
            &approver,
            now,
            if allow {
                "Allowed spend whose price is unknown".to_string()
            } else {
                "Blocked spend whose price is unknown".to_string()
            },
            json!({ "allow_unpriced": allow, "previous": before }),
        ))
    }

    /// A company's incidents, newest first.
    pub async fn incidents(
        &self,
        company: CompanyId,
        open_only: bool,
    ) -> BudgetResult<Vec<Incident>> {
        let mut conn = self.pool.acquire().await?;
        incidents::list(&mut conn, company, open_only).await
    }

    pub async fn incident(&self, id: IncidentId) -> BudgetResult<Incident> {
        let mut conn = self.pool.acquire().await?;
        incidents::get(&mut conn, id).await
    }

    /// Resolve an open incident with the owner's choice.
    ///
    /// - Raise and resume (warnings, hard stops): the new cap must be above
    ///   what is used now (recorded plus held), otherwise work would not resume.
    /// - Keep paused (hard stops, unpriced): nothing changes; the block lasts
    ///   until the period resets, or until prices are known or unpriced usage
    ///   is allowed.
    /// - Dismiss (warnings only).
    ///
    /// Raise and resume is owner only; the other choices need a manager.
    pub async fn resolve_incident(
        &self,
        id: IncidentId,
        resolution: Resolution,
        actor: &Actor,
        note: Option<String>,
    ) -> BudgetResult<Resolved> {
        let now = self.now();
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let incident = incidents::get(&mut tx, id).await?;
        let effect = match resolution {
            Resolution::RaiseAndResume { .. } => Effect::Loosens,
            Resolution::KeepPaused | Resolution::Dismiss => Effect::Tightens,
        };
        let approver = authorize(actor, incident.scope.company, effect)?;
        if !incident.is_open() {
            return Err(BudgetError::Conflict(format!(
                "budget incident {id} is already resolved"
            )));
        }
        if !resolution.allowed_for(incident.kind) {
            return Err(BudgetError::Invalid(format!(
                "{} is not a choice for a {} incident ({})",
                resolution.as_str(),
                incident.kind.as_str(),
                choices(incident.kind)
            )));
        }
        let mut raised_cap = None;
        let mut new_amount = None;
        let mut used_now = None;
        if let Resolution::RaiseAndResume { new_limit } = &resolution {
            if new_limit.metric() != incident.metric {
                return Err(BudgetError::Invalid(format!(
                    "the incident is about a {} cap; a {} limit cannot raise it",
                    incident.metric.as_str(),
                    new_limit.metric().as_str()
                )));
            }
            let units = new_limit.units()?;
            let used = used_units(&mut tx, &incident, now, self).await?;
            if units <= used {
                return Err(BudgetError::RaiseDoesNotResume {
                    requested: new_limit.to_string(),
                    used: format_units(incident.metric, used),
                });
            }
            let cap = store::upsert_cap(
                &mut tx,
                &incident.scope,
                incident.period,
                new_limit,
                &approver.user_id,
                now,
            )
            .await?;
            new_amount = Some(new_limit.stored_amount()?);
            used_now = Some(used);
            raised_cap = Some(cap);
        }
        incidents::resolve(
            &mut tx,
            id,
            resolution.as_str(),
            &approver.user_id,
            now,
            new_amount,
            note.as_deref(),
        )
        .await?;
        let incident = incidents::get(&mut tx, id).await?;
        tx.commit().await?;
        let audit = audit(
            "budget.incident.resolve",
            "budget_incident",
            id.to_string(),
            &incident.scope,
            &approver,
            now,
            match &resolution {
                Resolution::RaiseAndResume { new_limit } => format!(
                    "Raised the {} cap to {} and resumed work",
                    incident.period.as_str(),
                    new_limit
                ),
                Resolution::KeepPaused => "Kept work paused".to_string(),
                Resolution::Dismiss => "Dismissed the budget warning".to_string(),
            },
            json!({
                "kind": incident.kind, "resolution": resolution, "period": incident.period,
                "metric": incident.metric, "cap_amount": incident.cap_amount, "currency": incident.currency,
                "used_units_at_open": incident.used_units, "used_units_now": used_now, "note": note,
            }),
        );
        Ok(Resolved {
            incident,
            raised_cap,
            audit,
        })
    }
}

fn choices(kind: IncidentKind) -> &'static str {
    match kind {
        IncidentKind::Warning => "raise and resume, or dismiss",
        IncidentKind::HardStop => "raise and resume, or keep paused",
        IncidentKind::Unpriced => {
            "keep paused; to let work continue, allow unpriced usage for the company or set the model's price"
        }
    }
}

/// Recorded usage of `scope` in the current `period`, in the metric's units.
async fn recorded_units(
    conn: &mut SqliteConnection,
    scope: &Scope,
    period: Period,
    metric: Metric,
    now: DateTime<Utc>,
    gate: &BudgetGate,
) -> BudgetResult<i64> {
    let span = period.span(now, gate.offset)?;
    let r = spend::recorded(conn, scope, &span).await?;
    Ok(match metric {
        Metric::Money => r.cost_micros,
        Metric::Tokens => r.tokens,
    })
}

/// Recorded plus held usage of the incident's scope, period and metric now.
async fn used_units(
    conn: &mut SqliteConnection,
    incident: &Incident,
    now: DateTime<Utc>,
    gate: &BudgetGate,
) -> BudgetResult<i64> {
    let span = incident.period.span(now, gate.offset)?;
    let r = spend::recorded(conn, &incident.scope, &span).await?;
    let h = spend::held(conn, &incident.scope, now, None).await?;
    Ok(match incident.metric {
        Metric::Money => r.cost_micros.saturating_add(h.cost_micros),
        Metric::Tokens => r.tokens.saturating_add(h.tokens),
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn audit(
    action: &str,
    resource_kind: &str,
    resource_id: String,
    scope: &Scope,
    approver: &Approver,
    at: DateTime<Utc>,
    summary: String,
    details: serde_json::Value,
) -> AuditData {
    AuditData {
        action: action.to_string(),
        resource_kind: resource_kind.to_string(),
        resource_id,
        company_id: scope.company,
        employee_id: scope.employee,
        actor_id: approver.user_id.clone(),
        actor_session_id: approver.session_id.clone(),
        at,
        summary,
        details,
    }
}
