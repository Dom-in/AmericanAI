use super::*;

#[test]
fn backoff_restarts_once_immediately_then_doubles_to_the_cap() {
    let slot = Slot::new(Duration::from_secs(1));
    let (base, max) = (Duration::from_secs(1), Duration::from_secs(10));
    let delays: Vec<u64> = (0..7).map(|_| slot.fail(base, max).as_secs()).collect();
    assert_eq!(delays, [0, 1, 2, 4, 8, 10, 10]);
    assert!(slot.backoff_remaining().is_some());
    slot.mark_healthy();
    assert!(slot.backoff_remaining().is_none());
    assert_eq!(slot.fail(base, max), Duration::ZERO);
}
