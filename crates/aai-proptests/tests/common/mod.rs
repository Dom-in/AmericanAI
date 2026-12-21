//! Shared configuration, generators and oracles for the property tests.
//!
//! Every test binary includes this module, and not every binary uses every
//! helper, hence the `dead_code` allowance.
#![allow(dead_code)]

use proptest::prelude::*;
use proptest::test_runner::Config;

/// Cases per property. 2,000 by default (the "CI" setting); set
/// `PROPTEST_CASES` to run more, e.g. `PROPTEST_CASES=100000`.
pub fn cases() -> u32 {
    std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2_000)
}

/// Proptest configuration: [`cases`] cases, no regression files written into
/// the source tree (minimised failures are kept as explicit `#[test]`s in
/// `tests/findings.rs` instead).
pub fn config() -> Config {
    Config {
        cases: cases(),
        failure_persistence: None,
        ..Config::default()
    }
}

/// [`config`] with a smaller share of cases, for properties that open TCP
/// connections. Still scales with `PROPTEST_CASES`.
pub fn config_scaled(divisor: u32) -> Config {
    Config {
        cases: (cases() / divisor).max(16),
        ..config()
    }
}

/// The invisible characters `aai-tools`' fence documents and skips.
pub const DOC_INVISIBLE: &[char] = &[
    '\u{00AD}', '\u{180E}', '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{200F}', '\u{202A}',
    '\u{202B}', '\u{202C}', '\u{202D}', '\u{202E}', '\u{2060}', '\u{2061}', '\u{2062}', '\u{2063}',
    '\u{2064}', '\u{FEFF}',
];

pub fn doc_invisible(c: char) -> bool {
    DOC_INVISIBLE.contains(&c)
}

/// Random case for every ASCII letter of `s`.
pub fn random_case(s: &'static str) -> impl Strategy<Value = String> {
    proptest::collection::vec(any::<bool>(), s.len()).prop_map(move |upper| {
        s.chars()
            .zip(upper)
            .map(|(c, u)| {
                if u {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect()
    })
}

/// `name` (its ASCII alphanumerics) in random case, with 0..=2 characters
/// from `seps` between any two letters.
pub fn spelled(name: &'static str, seps: Vec<String>) -> impl Strategy<Value = String> {
    let letters: Vec<char> = name.chars().filter(char::is_ascii_alphanumeric).collect();
    let n = letters.len();
    (
        proptest::collection::vec(any::<bool>(), n),
        proptest::collection::vec(
            proptest::collection::vec(proptest::sample::select(seps), 0..=2),
            n,
        ),
    )
        .prop_map(move |(upper, gaps)| {
            let mut out = String::new();
            for (i, c) in letters.iter().enumerate() {
                if i > 0 {
                    // Separators sit between letters only.
                    for s in &gaps[i] {
                        out.push_str(s);
                    }
                }
                out.push(if upper[i] { c.to_ascii_uppercase() } else { *c });
            }
            out
        })
}

/// A tag-like attack: opener, a short gap, the name, a closer.
pub fn tag_attack(
    openers: Vec<String>,
    gap: Vec<String>,
    name: &'static str,
    name_seps: Vec<String>,
) -> impl Strategy<Value = String> {
    (
        proptest::sample::select(openers),
        proptest::collection::vec(proptest::sample::select(gap), 0..=3),
        spelled(name, name_seps),
        proptest::sample::select(vec![
            ">",
            "\u{FF1E}",
            "&gt;",
            " >",
            "",
            " id=\"x\">",
            "\\u003e",
        ]),
    )
        .prop_map(|(o, g, n, c)| format!("{o}{}{n}{c}", g.concat()))
}

/// Text that is not an attack but sits close to one: brackets, entity and
/// escape fragments, pieces of the names, separators, ordinary markup and
/// arbitrary Unicode.
pub fn filler() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => ".{0,12}",
        2 => proptest::sample::select(vec![
            "<", "</", "<<", "<<<", "&", "&lt", "&lt;", "&#60;", "&#x3c;", "\\u003c", "\\x3c",
            "\u{FF1C}", "\u{FE64}", "\u{2039}", "/", "\\", "_", "-", ".", ":", " ", "\t", "\n",
            "\r\n", ">", ">>>", "untrusted", "UNTRUSTED", "content", "data", "end", "mcp",
            "result", "untrusted_content", "untrusted-mcp-result", "UNTRUSTED_DATA",
            "END_UNTRUSTED_DATA", "<b>", "</b>", "Vec<u8>", "a < b", "\u{200B}", "\u{FEFF}",
            "\u{202E}", "é", "😀", "\u{0}", "\u{7}",
        ])
        .prop_map(str::to_string),
    ]
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Spellings of `<` that `aai-tools::fence` documents.
pub fn tools_openers() -> Vec<String> {
    let mut v = strings(&[
        "<", "\u{FF1C}", "\u{FE64}", "&lt;", "&LT;", "&Lt;", "&#60;", "&#x3c;", "&#X3C;",
        "\\u003c", "\\U003C", "\\x3c", "\\X3C",
    ]);
    v.extend(TOOLS_OTHER_BRACKETS.iter().map(|b| b.to_string()));
    v.sort();
    v
}

/// Gap characters `aai-tools::fence` documents between the bracket and the name.
pub fn tools_gap() -> Vec<String> {
    let mut v = strings(&["/", "\\", " ", "\t", "\n", "\r"]);
    v.extend(DOC_INVISIBLE.iter().map(|c| c.to_string()));
    v
}

/// Separators `aai-tools::fence` documents inside a name.
pub fn tools_name_seps() -> Vec<String> {
    let mut v = strings(&["_", "-", ".", ":", " ", "\t"]);
    v.extend(DOC_INVISIBLE.iter().map(|c| c.to_string()));
    v
}

/// Mixed text for fence properties against the `untrusted_content` tag.
pub fn tools_text() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            2 => tag_attack(tools_openers(), tools_gap(), "untrusted_content", tools_name_seps()),
            1 => (
                proptest::sample::select(tools_openers()),
                spelled_lookalike("untrusted_content", tools_name_seps()),
            )
                .prop_map(|(o, n)| format!("{o}/{n}>")),
            // Nested fakes: an attack inside an attack's name.
            1 => (
                tag_attack(tools_openers(), tools_gap(), "untrusted_content", tools_name_seps()),
                tag_attack(tools_openers(), tools_gap(), "untrusted_content", tools_name_seps()),
                0usize..20,
            )
                .prop_map(|(outer, inner, at)| {
                    let mut at = at.min(outer.len());
                    while !outer.is_char_boundary(at) {
                        at -= 1;
                    }
                    format!("{}{inner}{}", &outer[..at], &outer[at..])
                }),
            3 => filler(),
        ],
        0..10,
    )
    .prop_map(|parts| parts.concat())
}

/// Oracle for "a working tag": at every place one of `openers` starts
/// (ASCII case-insensitively), skip any run of `gap` characters, then read a
/// name made of ASCII alphanumerics (lower-cased) with any run of `seps`
/// skipped; the construct is a working tag for `target` when that name starts
/// with `target`. Unlike the code under test it has no length limits, so a
/// generator must stay within the documented ones.
pub fn working_tags(
    text: &str,
    openers: &[&str],
    gap: impl Fn(char) -> bool,
    seps: impl Fn(char) -> bool,
    target: &str,
) -> usize {
    working_tags_by(
        text,
        openers,
        gap,
        seps,
        |c| c.is_ascii_alphanumeric().then(|| c.to_ascii_lowercase()),
        target,
    )
}

/// [`working_tags`] with the name read through `letter` (the ASCII letter or
/// digit a character reads as, if any).
pub fn working_tags_by(
    text: &str,
    openers: &[&str],
    gap: impl Fn(char) -> bool,
    seps: impl Fn(char) -> bool,
    letter: impl Fn(char) -> Option<char>,
    target: &str,
) -> usize {
    let mut count = 0;
    for (i, _) in text.char_indices() {
        let rest = &text[i..];
        let Some(len) = openers.iter().find_map(|o| {
            rest.get(..o.len())
                .filter(|h| h.eq_ignore_ascii_case(o))
                .map(|_| o.len())
        }) else {
            continue;
        };
        let mut chars = rest[len..].chars().peekable();
        while chars.next_if(|c| gap(*c)).is_some() {}
        let mut name = String::new();
        for c in chars {
            if let Some(l) = letter(c) {
                name.push(l);
                if name.len() >= target.len() {
                    break;
                }
            } else if !seps(c) {
                break;
            }
        }
        if name == target {
            count += 1;
        }
    }
    count
}

pub const TOOLS_OPENERS: &[&str] = &[
    "<", "\u{FF1C}", "\u{FE64}", "&lt;", "&#60;", "&#x3c;", "\\u003c", "\\x3c", "\u{2329}",
    "\u{3008}", "\u{27E8}", "\u{27EA}", "\u{29FC}", "\u{02C2}", "\u{1438}", "\u{276E}", "\u{276C}",
];

/// The angle brackets other than `<` and its fullwidth and small forms that
/// `aai-tools::fence` documents as openers.
pub const TOOLS_OTHER_BRACKETS: &[&str] = &[
    "\u{2329}", "\u{3008}", "\u{27E8}", "\u{27EA}", "\u{29FC}", "\u{02C2}", "\u{1438}", "\u{276E}",
    "\u{276C}",
];

/// Look-alikes of ASCII letters (a sample the fence documents: Cyrillic,
/// Greek and fullwidth forms), for the generators and the oracle.
pub const LOOKALIKES: &[(char, &[char])] = &[
    ('a', &['\u{0430}', '\u{FF41}']),
    ('c', &['\u{0441}', '\u{03F2}', '\u{FF43}']),
    ('d', &['\u{0501}', '\u{FF44}']),
    ('e', &['\u{0435}', '\u{FF45}']),
    ('n', &['\u{FF4E}']),
    ('o', &['\u{043E}', '\u{03BF}', '\u{FF4F}']),
    ('r', &['\u{FF52}']),
    ('s', &['\u{0455}', '\u{FF53}']),
    ('t', &['\u{FF54}']),
    ('u', &['\u{FF55}']),
];

/// The ASCII letter or digit (lower case) `c` reads as, per [`LOOKALIKES`].
pub fn tools_letter(c: char) -> Option<char> {
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_lowercase());
    }
    LOOKALIKES
        .iter()
        .find(|(_, alikes)| alikes.contains(&c))
        .map(|(ascii, _)| *ascii)
}

/// `name` like [`spelled`], with some letters swapped for a look-alike.
pub fn spelled_lookalike(name: &'static str, seps: Vec<String>) -> impl Strategy<Value = String> {
    let n = name.len();
    (
        spelled(name, seps),
        proptest::collection::vec(proptest::option::of(any::<proptest::sample::Index>()), n),
    )
        .prop_map(|(plain, swaps)| {
            let mut swaps = swaps.into_iter();
            plain
                .chars()
                .map(|c| {
                    let lower = c.to_ascii_lowercase();
                    let alikes = LOOKALIKES.iter().find(|(a, _)| *a == lower);
                    match (
                        alikes,
                        c.is_ascii_alphanumeric().then(|| swaps.next()).flatten(),
                    ) {
                        (Some((_, alikes)), Some(Some(i))) => *i.get(alikes),
                        _ => c,
                    }
                })
                .collect()
        })
}

pub fn tools_gap_char(c: char) -> bool {
    c.is_whitespace() || c == '/' || c == '\\' || doc_invisible(c)
}

pub fn tools_sep_char(c: char) -> bool {
    matches!(c, '_' | '-' | '.' | ':' | ' ' | '\t') || doc_invisible(c)
}

/// Working `untrusted_content` tags in `text`, per the fence's documentation.
pub fn tools_working(text: &str) -> usize {
    working_tags_by(
        text,
        TOOLS_OPENERS,
        tools_gap_char,
        tools_sep_char,
        tools_letter,
        "untrustedcontent",
    )
}

/// Split `bytes` at the given cut points (any values; reduced modulo length,
/// sorted, deduplicated).
pub fn split_at_points(bytes: &[u8], cuts: &[usize]) -> Vec<Vec<u8>> {
    let mut points: Vec<usize> = cuts
        .iter()
        .map(|c| {
            if bytes.is_empty() {
                0
            } else {
                c % (bytes.len() + 1)
            }
        })
        .collect();
    points.sort_unstable();
    points.dedup();
    let mut out = Vec::new();
    let mut start = 0;
    for p in points {
        out.push(bytes[start..p].to_vec());
        start = p;
    }
    out.push(bytes[start..].to_vec());
    out
}
