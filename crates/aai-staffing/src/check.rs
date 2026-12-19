//! Chain validation and the per-step eligibility report the editor shows.
//!
//! Rejected: wrong format version or owner, no `try` block, too many blocks,
//! bad or repeated block ids, a missing or misplaced end block, a `wait`
//! first or out of range, bad attempts, empty conditions, a target whose
//! account is not connected, duplicates, loops (a block revisiting a model an
//! earlier "any account of the provider" block already covers) and every
//! `try` block the employee is not eligible for.

use crate::chain::{
    CHAIN_FORMAT_VERSION, Chain, ChainStep, MAX_ATTEMPTS, MAX_STEP_ID_LEN, MAX_STEPS,
    MAX_WAIT_SECONDS, ResolvedTarget, TryTarget,
};
use crate::eligibility::{Eligibility, EligibilityPolicy, StaffingSubject};
use crate::error::ChainProblem;
use crate::facts::{AvailableModel, ModelKey};
use crate::position::Requirements;
use crate::tier::Tier;
use aai_core::id::AccountId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// A connected account, as far as chains need to know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountInfo {
    pub provider: String,
    pub local: bool,
}

/// Connected accounts by id, built from the catalogue.
pub type AccountIndex = HashMap<AccountId, AccountInfo>;

pub fn account_index(models: &[AvailableModel]) -> AccountIndex {
    models
        .iter()
        .map(|m| {
            (
                m.account_id,
                AccountInfo {
                    provider: m.facts.key.provider.clone(),
                    local: m.facts.local,
                },
            )
        })
        .collect()
}

/// The model a target names, or why it cannot be resolved.
pub fn resolve(target: &TryTarget, accounts: &AccountIndex) -> Result<ResolvedTarget, String> {
    match target {
        TryTarget::Provider { provider, model_id } => Ok(ResolvedTarget {
            key: ModelKey::new(provider, model_id),
            local: false,
        }),
        TryTarget::Account {
            account_id,
            model_id,
        }
        | TryTarget::Local {
            account_id,
            model_id,
        } => {
            let info = accounts.get(account_id).ok_or_else(|| {
                "this account is not connected any more; pick another one".to_string()
            })?;
            if matches!(target, TryTarget::Local { .. }) && !info.local {
                return Err("this account is not on this computer; use a normal Try block".into());
            }
            Ok(ResolvedTarget {
                key: ModelKey::new(&info.provider, model_id),
                local: info.local,
            })
        }
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_STEP_ID_LEN
        && !id.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Every problem with `chain` for `subject`; empty when it may be saved.
pub fn validate_chain(
    chain: &Chain,
    subject: &StaffingSubject,
    policy: &dyn EligibilityPolicy,
    accounts: &AccountIndex,
) -> Vec<ChainProblem> {
    let mut out = Vec::new();
    if chain.version != CHAIN_FORMAT_VERSION {
        out.push(ChainProblem::chain(format!(
            "unsupported chain format {} (expected {CHAIN_FORMAT_VERSION})",
            chain.version
        )));
    }
    if chain.employee_id != subject.employee_id {
        out.push(ChainProblem::chain("the chain belongs to another employee"));
    }
    if chain.tries().next().is_none() {
        out.push(ChainProblem::chain("add at least one Try block"));
    }
    if chain.steps.len() > MAX_STEPS {
        out.push(ChainProblem::chain(format!(
            "a chain has at most {MAX_STEPS} blocks"
        )));
    }
    let ends = chain.steps.iter().filter(|s| s.is_end()).count();
    if ends == 0 && !chain.steps.is_empty() {
        out.push(ChainProblem::chain("end the chain with Ask me or Stop"));
    }
    let last = chain.steps.len().saturating_sub(1);
    let mut ids: HashMap<&str, usize> = HashMap::new();
    let mut exact: HashMap<(Option<AccountId>, ModelKey), usize> = HashMap::new();
    let mut any_of: HashMap<ModelKey, usize> = HashMap::new();
    for (i, step) in chain.steps.iter().enumerate() {
        let id = step.id();
        let p = |m: String| ChainProblem::step(i, id, m);
        if !valid_id(id) {
            out.push(p(format!(
                "a block id must be 1 to {MAX_STEP_ID_LEN} characters without spaces"
            )));
        } else if let Some(first) = ids.insert(id, i) {
            out.push(p(format!(
                "the block id is also used by block {}",
                first + 1
            )));
        }
        let t = match step {
            ChainStep::AskOwner { .. } | ChainStep::Stop { .. } => {
                if i != last {
                    out.push(p("an end block must be the last block".into()));
                }
                continue;
            }
            ChainStep::Wait(w) => {
                if !(1..=MAX_WAIT_SECONDS).contains(&w.seconds) {
                    out.push(p(format!("wait between 1 and {MAX_WAIT_SECONDS} seconds")));
                }
                if i == 0 {
                    out.push(p("a wait needs a Try block before it".into()));
                }
                continue;
            }
            ChainStep::Try(t) => t,
        };
        if !(1..=MAX_ATTEMPTS).contains(&t.max_attempts) {
            out.push(p(format!("attempts must be between 1 and {MAX_ATTEMPTS}")));
        }
        if t.on_failure.is_empty() {
            out.push(p("choose which problems move on to the next block".into()));
        }
        for (j, c) in t.on_failure.iter().enumerate() {
            if t.on_failure[..j].contains(c) {
                out.push(p(format!("the condition {} is listed twice", c.as_str())));
            }
        }
        let resolved = match resolve(&t.target, accounts) {
            Ok(r) => r,
            Err(m) => {
                out.push(p(m));
                continue;
            }
        };
        let key = resolved.key;
        if key.is_blank() {
            out.push(p("choose a provider and a model".into()));
            continue;
        }
        if let Some(first) = exact.insert((t.target.account_id(), key.clone()), i) {
            out.push(p(format!(
                "same model and account as block {}; raise its attempts instead",
                first + 1
            )));
        } else if let Some(&first) = any_of.get(&key).filter(|_| !resolved.local) {
            out.push(p(format!(
                "loops back: block {} already tries {key} on any {} account",
                first + 1,
                key.provider
            )));
        }
        if matches!(t.target, TryTarget::Provider { .. }) {
            any_of.entry(key.clone()).or_insert(i);
        }
        if let Eligibility::NotEligible { reasons } = policy.check(subject.employee_id, &key) {
            for r in reasons {
                out.push(p(r.message));
            }
        }
    }
    out
}

/// The editor's verdict for one block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepEligibility {
    pub eligible: bool,
    /// Plain-language reason when not eligible.
    pub reason: Option<String>,
}

/// `EligibilityReport` of the editor: the minimum tier and a verdict per
/// `try` block, keyed by block id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EligibilityReport {
    /// `None` when the position accepts any model.
    pub minimum_tier: Option<Tier>,
    pub steps: BTreeMap<String, StepEligibility>,
}

pub fn eligibility_report(
    chain: &Chain,
    subject: &StaffingSubject,
    policy: &dyn EligibilityPolicy,
    accounts: &AccountIndex,
    requirements: &Requirements,
) -> EligibilityReport {
    let min = requirements.min_tier(subject.position);
    let steps = chain
        .tries()
        .map(|t| {
            let verdict = match resolve(&t.target, accounts) {
                Err(m) => StepEligibility {
                    eligible: false,
                    reason: Some(m),
                },
                Ok(r) => match policy.check(subject.employee_id, &r.key) {
                    Eligibility::Eligible { .. } => StepEligibility {
                        eligible: true,
                        reason: None,
                    },
                    Eligibility::NotEligible { reasons } => StepEligibility {
                        eligible: false,
                        reason: Some(
                            reasons
                                .into_iter()
                                .map(|r| r.message)
                                .collect::<Vec<_>>()
                                .join("; "),
                        ),
                    },
                },
            };
            (t.id.clone(), verdict)
        })
        .collect();
    EligibilityReport {
        minimum_tier: (min != Tier::Unrated).then_some(min),
        steps,
    }
}

/// One employee a company-wide apply skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedEmployee {
    pub employee_name: String,
    pub reason: String,
}

/// `SaveResult` of the editor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveResult {
    /// Employees whose chain was written.
    pub saved: u32,
    pub skipped: Vec<SkippedEmployee>,
}
