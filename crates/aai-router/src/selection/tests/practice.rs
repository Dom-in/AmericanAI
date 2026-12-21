//! Practice mode serves only whoever the owner put on it.

use super::*;

/// Who may serve when the employee's list names `named`, and `pinned` first.
fn served_by(named: &[AccountId], pinned: Option<AccountId>, s: &Snapshot) -> Vec<AccountId> {
    let mut req = text_request();
    req.preferences = ModelPreferences {
        named_accounts: named.to_vec(),
        pinned_account: pinned,
        ..Default::default()
    };
    let chosen = select_candidates(&req, false, s, &SelectionConfig::default());
    chosen.candidates.iter().map(|c| c.account_id).collect()
}

#[test]
fn practice_mode_at_the_end_of_a_saved_list_does_not_finish_the_work() {
    let real = account(ProviderKind::Anthropic, "real");
    let practice = account(ProviderKind::Mock, "practice");
    let (r, p) = (real.id, practice.id);
    let models = vec![model(&real, "c"), model(&practice, "m")];
    let mut s = snapshot(vec![real, practice], models);

    // The real AI is resting: the work waits for it.
    s.accounts[0].health.unavailable_until = Some(s.now + Duration::hours(1));
    assert!(served_by(&[r, p], None, &s).is_empty());
    assert!(served_by(&[p], Some(r), &s).is_empty());

    // Chosen on purpose: pinned, or nothing else in the list.
    assert_eq!(served_by(&[r, p], Some(p), &s), [p]);
    assert_eq!(served_by(&[p], None, &s), [p]);
}
