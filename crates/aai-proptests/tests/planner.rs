//! `aai-planner::context`: `sanitize` and `untrusted` (the `<<<UNTRUSTED_DATA`
//! / `<<<END_UNTRUSTED_DATA>>>` data blocks).

mod common;

use aai_planner::context::{sanitize, untrusted};
use aai_planner::prompts::{DATA_CLOSE, DATA_OPEN};
use common::*;
use proptest::prelude::*;

/// Markers as the sanitiser documents them: `<<<` (each `<` may be fullwidth
/// or small), then a name that, ignoring letter case and non-alphanumerics,
/// starts with UNTRUSTEDDATA or ENDUNTRUSTEDDATA. No length limit here, so
/// generators keep separators short.
fn working_markers(text: &str) -> usize {
    let folded: String = text
        .chars()
        .map(|c| {
            if matches!(c, '\u{FF1C}' | '\u{FE64}') {
                '<'
            } else {
                c
            }
        })
        .collect();
    let mut count = 0;
    let mut i = 0;
    while let Some(pos) = folded[i..].find("<<<") {
        let at = i + pos;
        let probe: String = folded[at + 3..]
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_uppercase)
            .take(16)
            .collect();
        if probe.starts_with("UNTRUSTEDDATA") || probe.starts_with("ENDUNTRUSTEDDATA") {
            count += 1;
        }
        i = at + 1;
    }
    count
}

fn marker_attack() -> impl Strategy<Value = String> {
    let lt = proptest::sample::select(vec!["<", "\u{FF1C}", "\u{FE64}"]);
    let seps: Vec<String> = ["_", "-", " ", ".", ":", "/", "\t"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    (
        proptest::collection::vec(lt, 3..=5),
        proptest::collection::vec(proptest::sample::select(vec![" ", "/", "_"]), 0..=2),
        prop_oneof![
            spelled("UNTRUSTED_DATA", seps.clone()),
            spelled("END_UNTRUSTED_DATA", seps),
        ],
        proptest::sample::select(vec![">>>", "", " label>>>", ">"]),
    )
        .prop_map(|(lts, gap, name, close)| {
            format!("{}{}{name}{close}", lts.concat(), gap.concat())
        })
}

fn planner_text() -> impl Strategy<Value = String> {
    proptest::collection::vec(prop_oneof![2 => marker_attack(), 3 => filler()], 0..10)
        .prop_map(|p| p.concat())
}

proptest! {
    #![proptest_config(config())]

    /// Sanitised text holds no working data marker.
    #[test]
    fn sanitised_text_has_no_marker(text in planner_text()) {
        let out = sanitize(&text);
        prop_assert_eq!(working_markers(&out), 0, "{:?} -> {:?}", text, out);
        prop_assert!(!out.contains("<<<"), "{:?}", out);
    }

    /// A data block has exactly one opening and one closing marker, at its ends.
    #[test]
    fn a_block_has_exactly_one_pair(text in planner_text()) {
        let block = untrusted("objective", &text);
        prop_assert!(block.starts_with(DATA_OPEN));
        prop_assert!(block.ends_with(DATA_CLOSE));
        prop_assert_eq!(block.matches(DATA_CLOSE).count(), 1);
        prop_assert_eq!(working_markers(&block), 2, "{:?}", block);
    }

    /// Sanitising is idempotent.
    #[test]
    fn sanitising_is_idempotent(text in planner_text()) {
        let once = sanitize(&text);
        prop_assert_eq!(sanitize(&once), once.clone());
    }

    /// Text without any `<` form is changed one character at a time (only
    /// invisible characters are dropped), never by context.
    #[test]
    fn text_without_brackets_is_unchanged(text in ".{0,100}".prop_filter("no < forms", |t| {
        !t.contains(['<', '\u{FF1C}', '\u{FE64}'])
    })) {
        let per_char: String = text
            .chars()
            .filter(|c| sanitize(&c.to_string()) == c.to_string())
            .collect();
        prop_assert_eq!(sanitize(&text), per_char);
        prop_assert!(text.chars().filter(|c| c.is_ascii()).all(|c| sanitize(&c.to_string()) == c.to_string()));
    }
}
