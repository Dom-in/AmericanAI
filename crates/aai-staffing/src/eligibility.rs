//! Eligibility: may this employee use this model? A pure, deterministic check
//! in ordinary code, outside any model.
//!
//! The router calls it through [`EligibilityPolicy`] for every candidate
//! (chain steps and its own ranking alike), so a boss never silently falls
//! back to a weak model. When nothing eligible is left the answer is
//! [`RouteDecision::WaitForOwner`], never a downgrade.

use crate::facts::{ModelFacts, ModelKey, Support};
use crate::position::{Position, Requirements};
use crate::tier::{Tier, TierBook};
use aai_core::id::{CompanyId, EmployeeId};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What staffing needs to know about an employee.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaffingSubject {
    pub employee_id: EmployeeId,
    pub company_id: CompanyId,
    pub name: String,
    pub position: Position,
    /// The employee has tool permissions or its model policy requires tools.
    pub uses_tools: bool,
    /// Its model policy requires image input.
    pub needs_vision: bool,
}

/// The owner chose a model for one employee although staffing advised
/// against it (unrated, below the position's tier, missing a capability).
/// It covers exactly the warnings the owner accepted (`accepts`), and only
/// advice ([`IneligibleReason::is_advice`]); `reason` says them in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnratedOverride {
    pub id: String,
    pub employee_id: EmployeeId,
    pub model: ModelKey,
    pub reason: String,
    /// User id and session of the person who granted it.
    pub granted_by: String,
    pub session_id: String,
    pub granted_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revoked_by: Option<String>,
    pub revoke_reason: Option<String>,
    /// The warning codes it accepted. Empty: an override from before these
    /// were recorded, which covers only `unrated_boss`.
    #[serde(default)]
    pub accepts: Vec<String>,
}

impl UnratedOverride {
    pub fn is_active(&self) -> bool {
        self.revoked_at.is_none()
    }

    /// Whether it accepted `reason`: advice the owner was shown, never more.
    pub fn covers(&self, reason: &IneligibleReason) -> bool {
        reason.is_advice()
            && if self.accepts.is_empty() {
                reason.code == "unrated_boss"
            } else {
                self.accepts.contains(&reason.code)
            }
    }
}

/// The reason codes that are advice: what the owner may knowingly overrule.
/// An allow-list, so a new kind of reason is never overridable by default.
pub const ADVICE_CODES: [&str; 8] = [
    "unrated_boss",
    "tier_too_low",
    "no_tools",
    "failed_tool_probe",
    "no_structured_output",
    "failed_json_probe",
    "no_vision",
    "context_too_small",
];

/// Why a model may not be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IneligibleReason {
    /// Stable code for the UI: `unknown_model`, `unknown_employee`,
    /// `unrated_boss`, `tier_too_low`, `no_tools`, `failed_tool_probe`,
    /// `no_structured_output`, `failed_json_probe`, `no_vision`,
    /// `context_too_small`.
    pub code: String,
    pub message: String,
}

impl IneligibleReason {
    /// A recommendation the owner may knowingly overrule for one employee,
    /// as opposed to an impossibility (the model or employee does not exist).
    pub fn is_advice(&self) -> bool {
        ADVICE_CODES.contains(&self.code.as_str())
    }

    fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Eligibility {
    Eligible {
        tier: Tier,
        /// Allowed only because of the owner's override for this employee.
        via_override: bool,
    },
    NotEligible {
        reasons: Vec<IneligibleReason>,
    },
}

impl Eligibility {
    pub fn is_eligible(&self) -> bool {
        matches!(self, Eligibility::Eligible { .. })
    }

    pub fn reasons(&self) -> &[IneligibleReason] {
        match self {
            Eligibility::Eligible { .. } => &[],
            Eligibility::NotEligible { reasons } => reasons,
        }
    }
}

fn reported(s: Support) -> &'static str {
    match s {
        Support::No => "reports no",
        Support::Yes | Support::Unknown => "does not report",
    }
}

/// May `subject` use `key`? `facts` is `None` when no connected account
/// offers the model. Pure: same inputs, same answer.
pub fn eligible(
    subject: &StaffingSubject,
    key: &ModelKey,
    facts: Option<&ModelFacts>,
    tiers: &TierBook,
    reqs: &Requirements,
    overrides: &[UnratedOverride],
) -> Eligibility {
    let p = subject.position;
    let rule = reqs.rule(p);
    let tier = tiers.tier_of(key);
    let min = reqs.min_tier(p);
    let mut reasons = Vec::new();
    if tier == Tier::Unrated && p.is_boss() {
        reasons.push(IneligibleReason::new(
            "unrated_boss",
            format!(
                "{key} has no tier yet; a {p} needs a rated model of at least {} (or your explicit choice)",
                min.label()
            ),
        ));
    } else if !tier.at_least(min) {
        reasons.push(IneligibleReason::new(
            "tier_too_low",
            format!(
                "{key} is {}; a {p} needs {} or better",
                tier.label(),
                min.label()
            ),
        ));
    }
    let Some(f) = facts else {
        reasons.push(IneligibleReason::new(
            "unknown_model",
            format!("{key} is not offered by any connected account"),
        ));
        return Eligibility::NotEligible { reasons };
    };
    let c = f.capabilities;
    if subject.uses_tools && rule.require_tools_when_used && f.tools() != Support::Yes {
        reasons.push(if f.failed_probe(|p| p.tools) {
            IneligibleReason::new(
                "failed_tool_probe",
                format!(
                    "{} uses tools, and {key} failed the tool-use probe",
                    subject.name
                ),
            )
        } else {
            IneligibleReason::new(
                "no_tools",
                format!(
                    "{} uses tools, and the catalogue {} tool use for {key}",
                    subject.name,
                    reported(c.tools)
                ),
            )
        });
    }
    if rule.require_structured_output && f.structured_output() != Support::Yes {
        reasons.push(if f.failed_probe(|p| p.structured_output) {
            IneligibleReason::new(
                "failed_json_probe",
                format!("a {p} plans work, and {key} failed the structured-output probe"),
            )
        } else {
            IneligibleReason::new(
                "no_structured_output",
                format!(
                    "a {p} plans work, and the catalogue {} structured output for {key}",
                    reported(c.structured_output)
                ),
            )
        });
    }
    if subject.needs_vision && c.vision != Support::Yes {
        reasons.push(IneligibleReason::new(
            "no_vision",
            format!(
                "{} needs image input, and the catalogue {} it for {key}",
                subject.name,
                reported(c.vision)
            ),
        ));
    }
    if let Some(need) = rule.min_context_window {
        let probed_limit = f.probe.and_then(|p| p.context_failed_at);
        match (f.usable_context(), probed_limit) {
            (Some(have), _) if have >= need => {}
            (Some(have), Some(lost)) => reasons.push(IneligibleReason::new(
                "context_too_small",
                format!(
                    "{key} lost the start of a {lost}-token prompt in the probe (usable: {have}); a {p} needs {need}"
                ),
            )),
            (Some(have), None) => reasons.push(IneligibleReason::new(
                "context_too_small",
                format!("{key} has a {have}-token context window; a {p} needs {need}"),
            )),
            (None, _) => reasons.push(IneligibleReason::new(
                "context_too_small",
                format!("no context window is reported for {key}; a {p} needs {need} tokens"),
            )),
        }
    }
    if reasons.is_empty() {
        return Eligibility::Eligible {
            tier,
            via_override: false,
        };
    }
    // The owner's own choice for this employee outweighs the advice they
    // accepted, never more.
    let chosen = overrides.iter().any(|o| {
        o.is_active()
            && o.employee_id == subject.employee_id
            && o.model == *key
            && reasons.iter().all(|r| o.covers(r))
    });
    if chosen {
        Eligibility::Eligible {
            tier,
            via_override: true,
        }
    } else {
        Eligibility::NotEligible { reasons }
    }
}

/// Only advice is against it: the owner may choose it, warned.
pub fn only_advice(reasons: &[IneligibleReason]) -> bool {
    !reasons.is_empty() && reasons.iter().all(IneligibleReason::is_advice)
}

/// What the router asks before using a candidate. Implementations must be
/// deterministic and must fail closed (unknown employee or model: not eligible).
pub trait EligibilityPolicy: Send + Sync {
    fn check(&self, employee: EmployeeId, model: &ModelKey) -> Eligibility;

    /// The advice the owner accepted for `employee` and `model`: what
    /// [`check`](Self::check) would say without the owner's choice. Empty
    /// when the model is allowed without one (or the policy keeps no choices).
    fn accepted_warnings(&self, _employee: EmployeeId, _model: &ModelKey) -> Vec<IneligibleReason> {
        Vec::new()
    }
}

/// Everything [`eligible`] needs, loaded once (see
/// [`crate::StaffingService::snapshot`]).
#[derive(Debug, Clone, Default)]
pub struct PolicySnapshot {
    pub requirements: Requirements,
    pub tiers: TierBook,
    pub overrides: Vec<UnratedOverride>,
    pub subjects: HashMap<EmployeeId, StaffingSubject>,
    pub facts: HashMap<ModelKey, ModelFacts>,
}

impl PolicySnapshot {
    pub fn eligible_for(&self, subject: &StaffingSubject, key: &ModelKey) -> Eligibility {
        eligible(
            subject,
            key,
            self.facts.get(key),
            &self.tiers,
            &self.requirements,
            &self.overrides,
        )
    }
}

impl EligibilityPolicy for PolicySnapshot {
    fn check(&self, employee: EmployeeId, model: &ModelKey) -> Eligibility {
        match self.subjects.get(&employee) {
            Some(subject) => self.eligible_for(subject, model),
            None => Eligibility::NotEligible {
                reasons: vec![IneligibleReason::new(
                    "unknown_employee",
                    format!("employee {employee} is not known to staffing"),
                )],
            },
        }
    }

    fn accepted_warnings(&self, employee: EmployeeId, model: &ModelKey) -> Vec<IneligibleReason> {
        let Some(subject) = self.subjects.get(&employee) else {
            return Vec::new();
        };
        match self.eligible_for(subject, model) {
            Eligibility::Eligible {
                via_override: true, ..
            } => {
                // The same check without the owner's choices: what they accepted.
                eligible(
                    subject,
                    model,
                    self.facts.get(model),
                    &self.tiers,
                    &self.requirements,
                    &[],
                )
                .reasons()
                .to_vec()
            }
            _ => Vec::new(),
        }
    }
}

/// The router's next move after filtering.
#[derive(Debug, Clone, PartialEq)]
pub enum RouteDecision<T> {
    /// Eligible candidates, in the order given.
    Use(Vec<T>),
    /// Nothing eligible is left: hold the work and ask the owner.
    WaitForOwner {
        employee: EmployeeId,
        /// One line per rejected candidate.
        reasons: Vec<String>,
    },
}

/// Keep only the candidates `policy` allows, in order. Never widens the set.
pub fn filter_candidates<T>(
    policy: &dyn EligibilityPolicy,
    employee: EmployeeId,
    candidates: Vec<T>,
    key_of: impl Fn(&T) -> ModelKey,
) -> RouteDecision<T> {
    let mut kept = Vec::new();
    let mut reasons = Vec::new();
    for c in candidates {
        let key = key_of(&c);
        match policy.check(employee, &key) {
            Eligibility::Eligible { .. } => kept.push(c),
            Eligibility::NotEligible { reasons: r } => {
                reasons.extend(r.into_iter().map(|r| format!("{key}: {}", r.message)))
            }
        }
    }
    if kept.is_empty() {
        if reasons.is_empty() {
            reasons.push("no candidate model is connected".into());
        }
        RouteDecision::WaitForOwner { employee, reasons }
    } else {
        RouteDecision::Use(kept)
    }
}
