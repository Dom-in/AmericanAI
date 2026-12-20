use super::*;

fn ids<const N: usize>() -> [WorkflowId; N] {
    std::array::from_fn(|_| WorkflowId::new())
}

#[test]
fn circles_are_refused_however_long() {
    let [a, b, c, d] = ids();
    assert_eq!(check_link(&[], a, a), Err(LinkProblem::Circle));
    assert_eq!(check_link(&[(a, b)], b, a), Err(LinkProblem::Circle));
    assert_eq!(
        check_link(&[(a, b), (b, c), (c, d)], d, a),
        Err(LinkProblem::Circle)
    );
}

#[test]
fn a_chain_is_at_most_three_automations_counted_both_ways() {
    let [a, b, c, d] = ids();
    assert_eq!(check_link(&[(a, b)], b, c), Ok(()));
    assert_eq!(check_link(&[(b, c)], a, b), Ok(()));
    assert_eq!(
        check_link(&[(a, b), (b, c)], c, d),
        Err(LinkProblem::TooLong)
    );
    assert_eq!(
        check_link(&[(a, b), (c, d)], b, c),
        Err(LinkProblem::TooLong)
    );
    // Many followers of one automation are not a longer chain.
    assert_eq!(check_link(&[(a, b), (a, c)], a, d), Ok(()));
}

#[test]
fn an_existing_circle_elsewhere_does_not_hang_the_check() {
    let [a, b, c, d] = ids();
    assert_eq!(check_link(&[(a, b), (b, a)], c, d), Ok(()));
    assert_eq!(
        check_link(&[(a, b), (b, a)], a, c),
        Err(LinkProblem::TooLong)
    );
}
