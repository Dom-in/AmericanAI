//! Marketplace metadata: what a skill card shows, read from a skill's own
//! frontmatter or from a source's listing.
//!
//! Skills describe themselves in the open Agent Skills `metadata` map. This
//! crate reads these keys (all optional, all display text unless noted):
//!
//! | key | meaning |
//! |-----|---------|
//! | `category` | one of [`CATEGORIES`]; anything else is shown as `other` |
//! | `never` | one sentence on what the skill never does |
//! | `requires-apps` | app ids (space or comma separated) the skill needs connected, e.g. `github` |
//! | `network-hosts` | hosts (space or comma separated) the skill expects to reach. A skill folder without a manifest requests them; in a package they must also be in the manifest's `permissions.network_hosts` (the scan reports any that are not), because only granted permissions are reachable |
//! | `display-name` | a friendlier name than the `name` slug |
//!
//! Everything here comes from the package author and is untrusted. The one
//! label a package cannot give itself is "official": that is decided by
//! where the package came from (built into RivoBot), never by what it
//! says, and [`claims_first_party`] lets the scan flag packages that use the
//! RivoBot name anyway.

use crate::manifest::Permissions;
use crate::signature::SignatureState;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// What a source's listing says about a package, for the skill card and the
/// detail page. All of it is the publisher's (or the index's) claim until the
/// package has been fetched and reviewed; the review screen shows what the
/// package itself requests.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListingDetails {
    /// One of [`CATEGORIES`] or [`OTHER_CATEGORY`].
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub never: Option<String>,
    #[serde(default)]
    pub requires_apps: Vec<String>,
    /// Hosts the skills say they reach.
    #[serde(default)]
    pub network_hosts: Vec<String>,
    /// Permissions the package requests (from its manifest when the listing
    /// was read from the package itself, else as the index declared them).
    #[serde(default)]
    pub permissions: Option<Permissions>,
    /// Names of the skills in the package, when known.
    #[serde(default)]
    pub skills: Vec<String>,
    /// Agent profiles the package ships: their files (`contents.role_templates`)
    /// when the listing was read from the package, else the names the index gives.
    #[serde(default)]
    pub agents: Vec<String>,
    /// When the publisher says it last changed. Free text.
    #[serde(default)]
    pub updated: Option<String>,
    /// The signature as found when the listing was read from the package
    /// itself. `None` for index listings: checked when the package is added.
    #[serde(default)]
    pub signature: Option<SignatureState>,
    /// Public key the signature (or the index) names, lower-case hex.
    #[serde(default)]
    pub publisher_key: Option<String>,
}

/// Marketplace categories, in display order.
pub const CATEGORIES: &[&str] = &[
    "productivity",
    "documents",
    "design",
    "research",
    "data-analytics",
    "automation",
    "coding",
    "marketing-sales",
    "support",
    "business-admin",
    "education",
    "community",
];
/// Category of anything that names none, or one this build does not know.
pub const OTHER_CATEGORY: &str = "other";

const MAX_LIST_ITEMS: usize = 20;
const MAX_ITEM_CHARS: usize = 100;
const MAX_SUMMARY_CHARS: usize = 200;
const MAX_NEVER_CHARS: usize = 300;

/// The languages besides English that RivoBot's own skills have a summary in.
pub const SUMMARY_LOCALES: [&str; 7] = ["pl", "sv", "de", "es", "fr", "uk", "pt-BR"];

/// Skill name -> locale -> the card's one-line summary in that language, for
/// the built-in and official skills. Kept beside the skills, not in them, so a
/// translation never changes a package's content hash. Each entry also keeps,
/// under [`SUMMARY_SOURCE_KEY`], the English line it was translated from: when
/// the skill's own line changes, the translations are no longer shown.
const FIRST_PARTY_SUMMARIES: &str = include_str!("../data/skill-summaries.json");

/// The key of the English source line in each entry of the summaries file.
pub const SUMMARY_SOURCE_KEY: &str = "en";

fn first_party_table() -> &'static BTreeMap<String, BTreeMap<String, String>> {
    static TABLE: LazyLock<BTreeMap<String, BTreeMap<String, String>>> = LazyLock::new(|| {
        serde_json::from_str(FIRST_PARTY_SUMMARIES).unwrap_or_else(|e| {
            tracing::error!(error = %e, "the translated skill summaries cannot be read");
            BTreeMap::new()
        })
    });
    &TABLE
}

/// The English line the translations of `skill` were made from, if any.
pub fn first_party_summary_source(skill: &str) -> Option<&'static str> {
    first_party_table()
        .get(skill)
        .and_then(|e| e.get(SUMMARY_SOURCE_KEY))
        .map(String::as_str)
}

/// The translated summaries of one of RivoBot's own skills, given the
/// skill's current English summary. Empty when it has none, or when they were
/// made from a different English line (the skill changed since): the screen
/// then shows English rather than an old translation. Only for built-in and
/// official skills: a source's text is never replaced by ours.
pub fn first_party_summaries(skill: &str, english: &str) -> BTreeMap<String, String> {
    let Some(entry) = first_party_table().get(skill) else {
        return BTreeMap::new();
    };
    if entry.get(SUMMARY_SOURCE_KEY).map(String::as_str) != Some(english) {
        tracing::warn!(
            skill,
            "translated summaries are out of date; showing English"
        );
        return BTreeMap::new();
    }
    entry
        .iter()
        .filter(|(locale, _)| locale.as_str() != SUMMARY_SOURCE_KEY)
        .map(|(l, t)| (l.clone(), t.clone()))
        .collect()
}

/// Every skill that has translated summaries, for tests.
pub fn first_party_summary_skills() -> impl Iterator<Item = &'static str> {
    first_party_table().keys().map(String::as_str)
}

/// The marketplace category for a free-text value. Lenient about spelling
/// ("Data & Analytics", "docs", "dev"); unknown values map to `other`.
pub fn category_of(raw: Option<&str>) -> &'static str {
    let Some(raw) = raw else {
        return OTHER_CATEGORY;
    };
    let key: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    match key.as_str() {
        "productivity" | "planning" | "work" => "productivity",
        "documents" | "document" | "docs" | "writing" => "documents",
        "design" | "ux" | "ui" => "design",
        "research" => "research",
        "dataanalytics" | "data" | "analytics" | "dataandanalytics" => "data-analytics",
        "automation" | "automations" | "workflow" | "workflows" => "automation",
        "coding" | "code" | "development" | "dev" | "engineering" | "software" => "coding",
        "marketingsales" | "marketing" | "sales" | "marketingandsales" => "marketing-sales",
        "support" | "customersupport" => "support",
        "businessadmin" | "business" | "finance" | "hr" | "legal" | "operations" => {
            "business-admin"
        }
        "education" | "learning" | "teaching" => "education",
        "community" | "games" | "gaming" => "community",
        _ => OTHER_CATEGORY,
    }
}

/// Split a space- or comma-separated metadata value into clean, lower-case,
/// de-duplicated items. Items with characters outside `[a-z0-9._-]` are dropped.
pub fn list_field(raw: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw
        .unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
    {
        let item = item.trim().to_ascii_lowercase();
        let ok = !item.is_empty()
            && item.len() <= MAX_ITEM_CHARS
            && item
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if ok && !out.contains(&item) {
            out.push(item);
        }
        if out.len() >= MAX_LIST_ITEMS {
            break;
        }
    }
    out
}

/// Hosts a skill names in `metadata.network-hosts`.
pub fn skill_network_hosts(metadata: &BTreeMap<String, String>) -> Vec<String> {
    list_field(metadata.get("network-hosts").map(String::as_str))
}

/// Apps a skill names in `metadata.requires-apps`.
pub fn skill_required_apps(metadata: &BTreeMap<String, String>) -> Vec<String> {
    list_field(metadata.get("requires-apps").map(String::as_str))
}

/// What the skill says it never does, cleaned for display.
pub fn skill_never(metadata: &BTreeMap<String, String>) -> Option<String> {
    metadata
        .get("never")
        .map(|s| clip(s, MAX_NEVER_CHARS))
        .filter(|s| !s.trim().is_empty())
}

/// The one-line "Use when…" a card shows: the description's sentence that
/// starts with "Use when" (or "Use this when"), else its first sentence.
pub fn use_when(description: &str) -> String {
    let text = clip(description, 2000);
    let lower = text.to_lowercase();
    let start = ["use when", "use this when", "use it when"]
        .iter()
        .filter_map(|p| lower.find(p))
        .min();
    let from = match start {
        Some(i) if text.is_char_boundary(i) => &text[i..],
        _ => text.as_str(),
    };
    let sentence = match from.find(". ") {
        Some(end) => &from[..=end],
        None => from,
    };
    clip(sentence.trim(), MAX_SUMMARY_CHARS)
}

/// A card title: `display-name` when given, else the slug with its first letter capitalised.
pub fn display_name(name: &str, metadata: &BTreeMap<String, String>) -> String {
    if let Some(d) = metadata.get("display-name").map(|d| clip(d, 100))
        && !d.trim().is_empty()
    {
        return d.trim().to_string();
    }
    let spaced = name.replace(['-', '_'], " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Whether a name presents itself as RivoBot, or as AmericanAI as the app was called before
/// 0.1.5 (any spacing, case, punctuation or common look-alike letters). Only built-in content may.
pub fn claims_first_party(name: &str) -> bool {
    let folded: String = name
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            '0' => 'o',
            '1' | '!' => 'i',
            '4' | '@' => 'a',
            '3' => 'e',
            c if c.is_ascii_alphanumeric() => c,
            _ => ' ',
        })
        .collect();
    let words: Vec<&str> = folded.split_whitespace().collect();
    // The app's name, and the name it had before 0.1.5: "rivo bot" and "american ai" split in two.
    let named = |w: &str, name: &str| {
        w.strip_prefix(name)
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()))
    };
    words.iter().enumerate().any(|(i, w)| {
        named(w, "rivobot")
            || named(w, "americanai")
            || (*w == "rivo" && words.get(i + 1) == Some(&"bot"))
            || (*w == "american" && words.get(i + 1) == Some(&"ai"))
    })
}

/// Clean a list of items an index declared, the same way as metadata lists.
pub(crate) fn clean_list(items: &[String]) -> Vec<String> {
    list_field(Some(&items.join(" ")))
}

/// A hex public key, or nothing if it is not 64 hex characters.
pub(crate) fn clean_key(key: Option<&str>) -> Option<String> {
    key.map(str::trim)
        .filter(|k| k.len() == 64 && k.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
}

/// Free text from a listing, cleaned and capped.
pub(crate) fn clean_text(text: Option<&str>, max: usize) -> Option<String> {
    text.map(|t| clip(t, max))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn clip(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_are_lenient_and_unknown_is_other() {
        assert_eq!(category_of(Some("Data & Analytics")), "data-analytics");
        assert_eq!(category_of(Some("docs")), "documents");
        assert_eq!(category_of(Some(" Coding ")), "coding");
        assert_eq!(category_of(Some("astrology")), OTHER_CATEGORY);
        assert_eq!(category_of(None), OTHER_CATEGORY);
        for c in CATEGORIES {
            assert_eq!(category_of(Some(c)), *c);
        }
    }

    #[test]
    fn list_fields_are_cleaned() {
        assert_eq!(
            list_field(Some("api.github.com, GitHub.com  bad/host api.github.com")),
            ["api.github.com", "github.com"]
        );
        assert!(list_field(None).is_empty());
    }

    #[test]
    fn use_when_prefers_the_use_when_sentence() {
        assert_eq!(
            use_when("Turns notes into actions. Use when someone shares notes. Extra."),
            "Use when someone shares notes."
        );
        assert_eq!(use_when("Plain description. More."), "Plain description.");
    }

    #[test]
    fn display_names() {
        let mut m = BTreeMap::new();
        assert_eq!(display_name("meeting-actions", &m), "Meeting actions");
        m.insert("display-name".to_string(), "Meeting Actions".to_string());
        assert_eq!(display_name("meeting-actions", &m), "Meeting Actions");
    }

    #[test]
    fn first_party_claims_are_detected_through_disguises() {
        for name in [
            "RivoBot",
            "Rivo Bot",
            "rivobot2 official",
            "R1V0B0T",
            "Riv0-Bot Team",
            "AmericanAI",  // rebrand:keep: the old name stays first-party
            "American AI", // rebrand:keep: the old name stays first-party
            "american-ai official",
            "AMER1CAN A1",
            "Americ4n.AI Team",
        ] {
            assert!(claims_first_party(name), "{name}");
        }
        for name in [
            "Acme Ltd",
            "American Airlines",
            "Latin America AI Lab",
            "Rivoli Robotics",
            "RivoBotanics",
        ] {
            assert!(!claims_first_party(name), "{name}");
        }
    }
}
