//! Cost-aware ordering among equally suitable options: local first, then
//! free, then the cheapest known price, then unknown price.
//!
//! Only known facts count. A price comes from the model registry (the
//! candidate's pricing) or from an optional [`CostCatalog`] (the hook a model
//! catalogue crate can implement); free status only from a known zero price
//! or the catalogue saying so. Unknown is never treated as free or cheap.

use crate::selection::Candidate;
use aai_gateway::{ModelInfo, Pricing, ProviderKind};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// What a catalogue knows about a model's cost. Every field may be unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct CostFacts {
    /// `Some(true)` when the provider offers this model on a free tier.
    pub free_tier: Option<bool>,
    pub input_per_mtok: Option<f64>,
    pub output_per_mtok: Option<f64>,
}

/// Price and free-tier knowledge from outside the gateway registry (for
/// example a model catalogue). `None` means the catalogue knows nothing.
pub trait CostCatalog: Send + Sync {
    fn facts(&self, provider: ProviderKind, model_id: &str) -> Option<CostFacts>;
}

/// How an option ranks on cost. Order: `Local < Free < Priced(low..high) < Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CostClass {
    Local,
    Free,
    /// Input plus output price per million tokens, in USD.
    Priced {
        per_mtok_usd: f64,
    },
    Unknown,
}

impl CostClass {
    fn rank(self) -> (u8, f64) {
        match self {
            Self::Local => (0, 0.0),
            Self::Free => (1, 0.0),
            Self::Priced { per_mtok_usd } => (2, per_mtok_usd),
            Self::Unknown => (3, 0.0),
        }
    }

    pub fn cmp_cost(self, other: Self) -> Ordering {
        let (a, x) = self.rank();
        let (b, y) = other.rank();
        a.cmp(&b).then(x.total_cmp(&y))
    }
}

/// The cost class of a candidate from what is actually known.
pub fn cost_class(candidate: &Candidate, catalog: Option<&dyn CostCatalog>) -> CostClass {
    if candidate.local {
        return CostClass::Local;
    }
    remote_cost_class(
        candidate.provider,
        &candidate.model_id,
        candidate.pricing.as_ref(),
        catalog,
    )
}

/// [`cost_class`] of a model on an account, outside any choice.
pub(crate) fn registered_cost_class(
    provider: ProviderKind,
    model: &ModelInfo,
    catalog: Option<&dyn CostCatalog>,
) -> CostClass {
    if provider.descriptor().local {
        return CostClass::Local;
    }
    remote_cost_class(provider, &model.model_id, model.pricing.as_ref(), catalog)
}

fn remote_cost_class(
    provider: ProviderKind,
    model_id: &str,
    pricing: Option<&Pricing>,
    catalog: Option<&dyn CostCatalog>,
) -> CostClass {
    let facts = catalog.and_then(|c| c.facts(provider, model_id));
    if facts.and_then(|f| f.free_tier) == Some(true) {
        return CostClass::Free;
    }
    let (input, output) = match pricing {
        Some(p) => (Some(p.input_per_mtok), Some(p.output_per_mtok)),
        None => (
            facts.and_then(|f| f.input_per_mtok),
            facts.and_then(|f| f.output_per_mtok),
        ),
    };
    match (input, output) {
        (Some(i), Some(o)) if i == 0.0 && o == 0.0 => CostClass::Free,
        (Some(i), Some(o)) if i >= 0.0 && o >= 0.0 => CostClass::Priced {
            per_mtok_usd: i + o,
        },
        _ => CostClass::Unknown,
    }
}

/// Reorder `ranked` (router order, best first) so that among *equally
/// suitable* options the cheaper comes first. Equally suitable means the same
/// pin, the same certainty about required capabilities, the same need for
/// context trimming and the same owner-assigned tier. Groups keep the order in
/// which the router first ranked them; only order within a group changes.
pub fn order_by_cost<'a>(
    ranked: Vec<&'a Candidate>,
    cost: &dyn Fn(&Candidate) -> CostClass,
) -> Vec<&'a Candidate> {
    type Key = (bool, bool, bool, Option<u8>);
    let key = |c: &Candidate| -> Key {
        (
            c.pinned,
            c.capability_certain,
            c.needs_context_fitting,
            c.tier,
        )
    };
    let mut groups: Vec<Key> = Vec::new();
    let mut keyed: Vec<(usize, CostClass, usize, &'a Candidate)> = ranked
        .into_iter()
        .enumerate()
        .map(|(rank, c)| {
            let k = key(c);
            let group = groups.iter().position(|g| *g == k).unwrap_or_else(|| {
                groups.push(k);
                groups.len() - 1
            });
            (group, cost(c), rank, c)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp_cost(b.1)).then(a.2.cmp(&b.2)));
    keyed.into_iter().map(|(_, _, _, c)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fallback::test_db::candidate;
    use aai_core::id::AccountId;
    use aai_gateway::InfoSource;

    struct Catalog;
    impl CostCatalog for Catalog {
        fn facts(&self, _p: ProviderKind, model_id: &str) -> Option<CostFacts> {
            match model_id {
                "free-tier" => Some(CostFacts {
                    free_tier: Some(true),
                    ..Default::default()
                }),
                "catalogued" => Some(CostFacts {
                    free_tier: Some(false),
                    input_per_mtok: Some(1.0),
                    output_per_mtok: Some(2.0),
                }),
                _ => None,
            }
        }
    }

    fn priced(model: &str, input: f64, output: f64) -> Candidate {
        let mut c = candidate(AccountId::new(), ProviderKind::OpenAi, model);
        c.pricing = Some(Pricing {
            input_per_mtok: input,
            output_per_mtok: output,
            source: InfoSource::Provider,
        });
        c
    }

    #[test]
    fn classes_come_only_from_known_facts() {
        let mut local = candidate(AccountId::new(), ProviderKind::Ollama, "llama");
        local.local = true;
        assert_eq!(cost_class(&local, None), CostClass::Local);
        assert_eq!(cost_class(&priced("zero", 0.0, 0.0), None), CostClass::Free);
        assert_eq!(
            cost_class(&priced("p", 3.0, 15.0), None),
            CostClass::Priced { per_mtok_usd: 18.0 }
        );
        let unknown = candidate(AccountId::new(), ProviderKind::OpenAi, "mystery");
        assert_eq!(cost_class(&unknown, None), CostClass::Unknown, "never free");
        assert_eq!(cost_class(&unknown, Some(&Catalog)), CostClass::Unknown);
        let free = candidate(AccountId::new(), ProviderKind::OpenAi, "free-tier");
        assert_eq!(cost_class(&free, Some(&Catalog)), CostClass::Free);
        let cat = candidate(AccountId::new(), ProviderKind::OpenAi, "catalogued");
        assert_eq!(
            cost_class(&cat, Some(&Catalog)),
            CostClass::Priced { per_mtok_usd: 3.0 }
        );
    }

    #[test]
    fn cheaper_first_only_within_equally_suitable_groups() {
        let dear = priced("dear", 10.0, 10.0);
        let cheap = priced("cheap", 1.0, 1.0);
        let unknown = candidate(AccountId::new(), ProviderKind::OpenAi, "unknown");
        let mut stronger = priced("stronger", 50.0, 50.0);
        stronger.tier = Some(5);
        let mut free = priced("free", 0.0, 0.0);
        free.capability_certain = false;
        let ranked = vec![&stronger, &unknown, &dear, &free, &cheap];
        let ordered: Vec<&str> = order_by_cost(ranked, &|c| cost_class(c, None))
            .iter()
            .map(|c| c.model_id.as_str())
            .collect();
        // The tier-5 model stays first; the free model with unconfirmed
        // capabilities stays last; within the middle group, cheapest first.
        assert_eq!(
            ordered,
            vec!["stronger", "cheap", "dear", "unknown", "free"]
        );
    }

    #[test]
    fn cost_order_is_total() {
        let order = [
            CostClass::Local,
            CostClass::Free,
            CostClass::Priced { per_mtok_usd: 1.0 },
            CostClass::Priced { per_mtok_usd: 2.0 },
            CostClass::Unknown,
        ];
        for w in order.windows(2) {
            assert_eq!(w[0].cmp_cost(w[1]), Ordering::Less);
        }
    }
}
