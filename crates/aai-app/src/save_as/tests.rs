use super::Cost;
use aai_analytics::task_cost::TaskSpend;

fn spend(requests: u64, unpriced: u64, usd: f64) -> TaskSpend {
    TaskSpend {
        requests,
        priced_requests: requests - unpriced,
        unpriced_requests: unpriced,
        known_cost_usd: usd,
        ..Default::default()
    }
}

#[test]
fn spend_is_known_only_when_every_request_had_a_price() {
    assert_eq!(Cost::of_spend(&spend(0, 0, 0.0)), Cost::Unknown);
    assert_eq!(
        Cost::of_spend(&spend(3, 0, 0.25)),
        Cost::Known { usd: 0.25 }
    );
    assert_eq!(
        Cost::of_spend(&spend(3, 1, 0.25)),
        Cost::AtLeast { usd: 0.25 }
    );
    assert_eq!(Cost::of_spend(&spend(3, 3, 0.0)), Cost::Unknown);
}

#[test]
fn anything_unknown_makes_a_total_a_lower_bound_at_most() {
    use Cost::*;
    let k = |usd| Known { usd };
    assert_eq!(k(1.0).and(k(2.0)), k(3.0));
    assert_eq!(k(1.0).and(Unknown), AtLeast { usd: 1.0 });
    assert_eq!(Unknown.and(k(1.0)), AtLeast { usd: 1.0 });
    assert_eq!(k(0.0).and(Unknown), Unknown);
    assert_eq!(Unknown.and(Unknown), Unknown);
    assert_eq!(AtLeast { usd: 1.0 }.and(k(1.0)), AtLeast { usd: 2.0 });
}
