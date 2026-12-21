//! Auto-setup: propose an ordered fallback chain from what the owner actually
//! has connected. A proposal is only a proposal; it never applies itself.
//!
//! 1. Keep only models the employee is eligible for.
//! 2. Order by the owner's preference: quality first (tier, then measured
//!    acceptance, then price) or cost first (local, free tier, cheapest known
//!    price; an unknown price is last, never free).
//! 3. Spread providers: each provider's best model comes before any
//!    provider's second, so one outage does not take out the whole chain.
//! 4. For boss positions, local models go last (they were only kept if
//!    eligible). This wins over "cost first".
//! 5. Cut to `max_steps`, with a one-line reason per step.

use crate::chain::{Chain, ChainStep, FailureCondition, TryStep, TryTarget};
use crate::eligibility::{Eligibility, PolicySnapshot, StaffingSubject};
use crate::facts::{AvailableModel, ModelFacts, ModelKey, ModelReviewStats, ReviewStatsSource};
use crate::position::Position;
use crate::tier::Tier;
use aai_core::id::EmployeeId;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

/// Id of the end block a proposal finishes with.
pub const PROPOSAL_END_ID: &str = "end";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preference {
    #[default]
    QualityFirst,
    CostFirst,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProposalPrefs {
    pub preference: Preference,
    /// Most `try` blocks proposed.
    pub max_steps: usize,
    pub on_failure: Vec<FailureCondition>,
    pub max_attempts: u32,
    /// Measured acceptance orders models only with at least this many reviews.
    pub min_reviews_for_ordering: u32,
}

impl Default for ProposalPrefs {
    fn default() -> Self {
        Self {
            preference: Preference::QualityFirst,
            max_steps: 4,
            on_failure: vec![FailureCondition::Any],
            max_attempts: 2,
            min_reviews_for_ordering: 20,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExcludedModel {
    pub model: ModelKey,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChainProposal {
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub position: Position,
    pub preference: Preference,
    /// `try` blocks, then an `ask_owner` end block; empty when nothing is eligible.
    pub steps: Vec<ChainStep>,
    /// One line per block id: why this model, in this place.
    pub reasons: BTreeMap<String, String>,
    /// One line about the proposal as a whole.
    pub summary: Option<String>,
    /// Tier per `try` block id.
    pub tiers: BTreeMap<String, Tier>,
    /// Connected models left out, with why.
    pub excluded: Vec<ExcludedModel>,
    /// Distinct providers in the proposed blocks.
    pub providers: usize,
}

impl ChainProposal {
    /// The proposal as a chain the owner can review and save.
    pub fn to_chain(&self) -> Chain {
        Chain::new(self.employee_id, self.steps.clone())
    }
}

/// The built-in practice mode's provider id (`ProviderKind::Mock`).
const PRACTICE_PROVIDER: &str = "mock";

struct Opt<'a> {
    key: ModelKey,
    facts: &'a ModelFacts,
    accounts: Vec<&'a AvailableModel>,
    tier: Tier,
    via_override: bool,
    stats: Option<ModelReviewStats>,
    measured: Option<f64>,
}

fn price_order(a: &ModelFacts, b: &ModelFacts) -> Ordering {
    a.price
        .cost_class()
        .cmp(&b.price.cost_class())
        .then_with(|| match (a.price.known_total(), b.price.known_total()) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            _ => Ordering::Equal,
        })
}

fn tier_rank(t: Tier) -> u8 {
    t.rank().unwrap_or(0)
}

fn compare(pref: Preference, a: &Opt, b: &Opt) -> Ordering {
    let quality = || {
        tier_rank(b.tier)
            .cmp(&tier_rank(a.tier))
            .then_with(|| match (a.measured, b.measured) {
                (Some(x), Some(y)) => y.total_cmp(&x),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            })
    };
    let ord = match pref {
        Preference::QualityFirst => quality().then_with(|| price_order(a.facts, b.facts)),
        Preference::CostFirst => price_order(a.facts, b.facts).then_with(quality),
    };
    ord.then_with(|| a.key.cmp(&b.key))
}

/// Propose a chain for `subject` from `available`. Pure and deterministic.
pub fn propose_chain(
    subject: &StaffingSubject,
    available: &[AvailableModel],
    snapshot: &PolicySnapshot,
    stats: &dyn ReviewStatsSource,
    prefs: &ProposalPrefs,
) -> ChainProposal {
    let mut groups: BTreeMap<ModelKey, Vec<&AvailableModel>> = BTreeMap::new();
    for m in available {
        groups.entry(m.facts.key.clone()).or_default().push(m);
    }
    let mut options = Vec::new();
    let mut excluded = Vec::new();
    for (key, mut accounts) in groups {
        accounts.sort_by_key(|a| a.account_id);
        let facts = &accounts[0].facts;
        let e = crate::eligibility::eligible(
            subject,
            &key,
            Some(facts),
            &snapshot.tiers,
            &snapshot.requirements,
            &snapshot.overrides,
        );
        match e {
            Eligibility::Eligible { tier, via_override } => {
                let st = stats.review_stats(&key);
                let measured = st
                    .as_ref()
                    .filter(|s| s.reviewed >= prefs.min_reviews_for_ordering)
                    .and_then(ModelReviewStats::acceptance_rate);
                options.push(Opt {
                    key,
                    facts,
                    accounts,
                    tier,
                    via_override,
                    stats: st,
                    measured,
                });
            }
            Eligibility::NotEligible { reasons } => excluded.push(ExcludedModel {
                model: key,
                reasons: reasons.into_iter().map(|r| r.message).collect(),
            }),
        }
    }
    // Practice mode always answers, with nothing real: behind a real model it
    // would finish the work that model could not do.
    if options.iter().any(|o| o.key.provider != PRACTICE_PROVIDER) {
        options.retain(|o| {
            let real = o.key.provider != PRACTICE_PROVIDER;
            if !real {
                excluded.push(ExcludedModel {
                    model: o.key.clone(),
                    reasons: vec!["practice mode is not a real AI".into()],
                });
            }
            real
        });
    }
    options.sort_by(|a, b| compare(prefs.preference, a, b));
    // Spread providers: n-th model of a provider after every provider's (n-1)-th.
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut ranked: Vec<(usize, Opt)> = options
        .into_iter()
        .map(|o| {
            let n = seen.entry(o.key.provider.clone()).or_insert(0);
            *n += 1;
            (*n, o)
        })
        .collect();
    ranked.sort_by_key(|(n, _)| *n);
    let mut ordered: Vec<Opt> = ranked.into_iter().map(|(_, o)| o).collect();
    if subject.position.is_boss() {
        ordered.sort_by_key(|o| o.facts.local);
    }
    ordered.truncate(prefs.max_steps);
    let mut providers: Vec<&str> = ordered.iter().map(|o| o.key.provider.as_str()).collect();
    providers.sort_unstable();
    providers.dedup();
    let providers = providers.len();
    let (steps, reasons, tiers) = build_steps(subject, &ordered, prefs);
    let summary = if steps.is_empty() {
        format!(
            "No connected model is eligible for this {}; {} will wait and ask you rather than use a weaker model.",
            subject.position, subject.name
        )
    } else {
        format!(
            "{} model{} across {providers} provider{}, {}; ends by asking you.",
            tiers.len(),
            if tiers.len() == 1 { "" } else { "s" },
            if providers == 1 { "" } else { "s" },
            match prefs.preference {
                Preference::QualityFirst => "best quality first",
                Preference::CostFirst => "lowest cost first",
            }
        )
    };
    ChainProposal {
        employee_id: subject.employee_id,
        employee_name: subject.name.clone(),
        position: subject.position,
        preference: prefs.preference,
        providers,
        steps,
        reasons,
        summary: Some(summary),
        tiers,
        excluded,
    }
}

type Built = (
    Vec<ChainStep>,
    BTreeMap<String, String>,
    BTreeMap<String, Tier>,
);

fn build_steps(subject: &StaffingSubject, ordered: &[Opt], prefs: &ProposalPrefs) -> Built {
    let mut steps = Vec::new();
    let mut reasons = BTreeMap::new();
    let mut tiers = BTreeMap::new();
    let mut first_of: HashMap<&str, usize> = HashMap::new();
    for (i, o) in ordered.iter().enumerate() {
        let provider = o.key.provider.as_str();
        let model_id = o.key.model_id.clone();
        let account_id = o.accounts[0].account_id;
        let target = if o.facts.local {
            TryTarget::Local {
                account_id,
                model_id,
            }
        } else if o.accounts.len() == 1 {
            TryTarget::Account {
                account_id,
                model_id,
            }
        } else {
            TryTarget::Provider {
                provider: provider.to_string(),
                model_id,
            }
        };
        let mut parts = vec![format!(
            "{} tier{}",
            o.tier.label(),
            if o.via_override {
                " (allowed by your override)"
            } else {
                ""
            }
        )];
        parts.push(match &target {
            TryTarget::Provider { .. } => {
                format!("any of {} {provider} accounts", o.accounts.len())
            }
            TryTarget::Local { .. } => format!("on this computer, {}", o.accounts[0].account_name),
            TryTarget::Account { .. } => format!("account {}", o.accounts[0].account_name),
        });
        match &o.stats {
            Some(s) if s.reviewed >= prefs.min_reviews_for_ordering => parts.push(s.describe()),
            Some(s) => parts.push(format!("only {} reviews so far", s.reviewed)),
            None => {}
        }
        parts.push(o.facts.price.describe());
        match first_of.get(provider) {
            Some(&first) => parts.push(format!("same provider as step {}", first + 1)),
            None if i > 0 => parts.push("a different provider from the steps above".into()),
            None => {}
        }
        if subject.position.is_boss() && o.facts.local {
            parts.push(format!("local model, kept last for a {}", subject.position));
        }
        first_of.entry(provider).or_insert(i);
        let id = format!("step-{}", i + 1);
        reasons.insert(id.clone(), parts.join("; "));
        tiers.insert(id.clone(), o.tier);
        steps.push(ChainStep::Try(TryStep {
            id,
            target,
            max_attempts: prefs.max_attempts,
            on_failure: prefs.on_failure.clone(),
        }));
    }
    if !steps.is_empty() {
        reasons.insert(
            PROPOSAL_END_ID.to_string(),
            format!(
                "if every block above fails, {} waits and asks you; never a weaker model",
                subject.name
            ),
        );
        steps.push(ChainStep::AskOwner {
            id: PROPOSAL_END_ID.to_string(),
        });
    }
    (steps, reasons, tiers)
}

/// Proposals for several employees (a whole company) at once.
pub fn propose_for_company(
    subjects: &[StaffingSubject],
    available: &[AvailableModel],
    snapshot: &PolicySnapshot,
    stats: &dyn ReviewStatsSource,
    prefs: &ProposalPrefs,
) -> Vec<ChainProposal> {
    subjects
        .iter()
        .map(|s| propose_chain(s, available, snapshot, stats, prefs))
        .collect()
}
