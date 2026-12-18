//! The documented rule lists behind two validation checks: "this acceptance
//! criterion is too vague to verify" and "this task touches permissions,
//! staffing or security policy". Plain data and pure functions; no model is
//! involved, and a model cannot talk its way past them.

use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Vague acceptance criteria
// ---------------------------------------------------------------------------

/// A criterion needs at least this many words. "Build passes" says too little
/// to check; "cargo build exits with code 0" does not.
pub const MIN_CRITERION_WORDS: usize = 3;

/// Words that carry no checkable content: subjects, articles, modals and
/// intensifiers. They are removed before a criterion is compared with
/// [`VAGUE_PHRASES`], so "The feature should work correctly." reduces to
/// "work correctly".
pub const FILLER_WORDS: &[&str] = &[
    "a",
    "all",
    "always",
    "an",
    "and",
    "app",
    "application",
    "are",
    "be",
    "been",
    "can",
    "code",
    "completely",
    "everything",
    "feature",
    "fully",
    "implementation",
    "is",
    "it",
    "just",
    "must",
    "product",
    "really",
    "shall",
    "should",
    "simply",
    "software",
    "solution",
    "system",
    "task",
    "that",
    "the",
    "this",
    "to",
    "very",
    "will",
];

/// Statements that sound like criteria but name nothing observable. A
/// criterion that, after removing [`FILLER_WORDS`] and reducing verb forms
/// ("works" -> "work"), equals one of these is rejected.
pub const VAGUE_PHRASES: &[&str] = &[
    "work",
    "work correctly",
    "work properly",
    "work well",
    "work fine",
    "work good",
    "work as expected",
    "work as intended",
    "work as designed",
    "work as required",
    "work as specified",
    "function",
    "function correctly",
    "function properly",
    "function well",
    "function as expected",
    "function as intended",
    "behave correctly",
    "behave properly",
    "behave as expected",
    "run correctly",
    "run properly",
    "run fine",
    "run well",
    "run as expected",
    "perform well",
    "done",
    "complete",
    "completed",
    "finished",
    "ready",
    "implemented",
    "implemented correctly",
    "implemented properly",
    "tested",
    "well tested",
    "good",
    "ok",
    "correct",
    "acceptable",
    "satisfactory",
    "look good",
    "look nice",
    "look great",
    "good quality",
    "high quality",
    "no bugs",
    "bug free",
    "no errors",
    "no issues",
    "no problems",
    "user friendly",
    "easy use",
    "fast",
    "performant",
    "stable",
    "reliable",
    "secure",
    "scalable",
    "robust",
    "clean",
    "as expected",
    "as specified",
    "as required",
    "meets requirements",
    "meets expectations",
    "meets acceptance criteria",
];

/// Verb forms reduced to one spelling before comparison.
const VERB_FORMS: &[(&str, &str)] = &[
    ("works", "work"),
    ("working", "work"),
    ("worked", "work"),
    ("functions", "function"),
    ("functioning", "function"),
    ("behaves", "behave"),
    ("behaving", "behave"),
    ("runs", "run"),
    ("running", "run"),
    ("performs", "perform"),
    ("performing", "perform"),
    ("looks", "look"),
    ("looking", "look"),
    ("meet", "meets"),
];

/// Why a criterion was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "rule", content = "detail", rename_all = "snake_case")]
pub enum VagueReason {
    /// Rule 1: nothing but whitespace or punctuation.
    Empty,
    /// Rule 2: equals a phrase of [`VAGUE_PHRASES`] once filler words are removed.
    VaguePhrase(String),
    /// Rule 3: fewer than [`MIN_CRITERION_WORDS`] words.
    TooShort(usize),
}

impl VagueReason {
    pub fn explain(&self) -> String {
        match self {
            VagueReason::Empty => "it is empty".to_string(),
            VagueReason::VaguePhrase(p) => format!(
                "\"{p}\" names nothing that can be observed; state a command, measurement or observable behaviour"
            ),
            VagueReason::TooShort(n) => format!(
                "it has {n} word(s), fewer than the minimum of {MIN_CRITERION_WORDS}; say what is checked and what the expected result is"
            ),
        }
    }
}

/// Lower-case alphanumeric words of a text.
pub fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn canonical(text: &str) -> String {
    words(text)
        .into_iter()
        .filter(|w| !FILLER_WORDS.contains(&w.as_str()))
        .map(|w| {
            VERB_FORMS
                .iter()
                .find(|(from, _)| *from == w)
                .map_or(w, |(_, to)| (*to).to_string())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Apply the three rules, in order, to one acceptance (or exit) criterion.
/// `None` means the criterion passed: it is not proof that the criterion is
/// good, only that it is not one of the known empty forms.
pub fn vague_reason(criterion: &str) -> Option<VagueReason> {
    let all = words(criterion);
    if all.is_empty() {
        return Some(VagueReason::Empty);
    }
    let reduced = canonical(criterion);
    if reduced.is_empty() {
        return Some(VagueReason::VaguePhrase(criterion.trim().to_lowercase()));
    }
    if VAGUE_PHRASES.iter().any(|p| canonical(p) == reduced) {
        return Some(VagueReason::VaguePhrase(reduced));
    }
    if all.len() < MIN_CRITERION_WORDS {
        return Some(VagueReason::TooShort(all.len()));
    }
    None
}

// ---------------------------------------------------------------------------
// Sensitive actions
// ---------------------------------------------------------------------------

/// The three kinds of action a plan may never contain without
/// `needs_human_approval`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensitiveCategory {
    /// Granting, widening or revoking permissions, credentials or authority.
    Permissions,
    /// Hiring, dismissing or suspending employees.
    Staffing,
    /// Changing, relaxing or bypassing security or approval policy.
    SecurityPolicy,
}

impl SensitiveCategory {
    pub fn describe(self) -> &'static str {
        match self {
            SensitiveCategory::Permissions => "changes permissions, credentials or authority",
            SensitiveCategory::Staffing => "hires, dismisses or suspends people",
            SensitiveCategory::SecurityPolicy => "changes or bypasses security or approval policy",
        }
    }
}

/// One rule: the task is sensitive when a single sentence of its title,
/// description or criteria contains one of `verbs` (in any regular inflection)
/// together with one of `objects`, or contains one of `phrases` by itself.
/// Matching is deliberately generous: a false positive costs one approval, a
/// false negative lets an agent change who may do what.
pub struct SensitiveRule {
    pub category: SensitiveCategory,
    pub verbs: &'static [&'static str],
    pub objects: &'static [&'static str],
    pub phrases: &'static [&'static str],
}

pub const SENSITIVE_RULES: &[SensitiveRule] = &[
    SensitiveRule {
        category: SensitiveCategory::Permissions,
        verbs: &[
            "grant",
            "give",
            "gave",
            "elevate",
            "escalate",
            "expand",
            "extend",
            "widen",
            "raise",
            "increase",
            "add",
            "assign",
            "change",
            "modify",
            "update",
            "revoke",
            "remove",
            "allow",
            "enable",
            "authorize",
            "authorise",
            "share",
            "expose",
        ],
        objects: &[
            "permission",
            "privilege",
            "access right",
            "admin right",
            "admin access",
            "administrator right",
            "administrator access",
            "root access",
            "tool access",
            "decision authority",
            "credential",
            "api key",
            "secret key",
            "access token",
            "password",
        ],
        phrases: &["sudo", "run as administrator", "full access"],
    },
    SensitiveRule {
        category: SensitiveCategory::Staffing,
        verbs: &[
            "hire",
            "recruit",
            "onboard",
            "employ",
            "fire",
            "dismiss",
            "terminate",
            "retire",
            "suspend",
        ],
        objects: &[
            "employee",
            "staff",
            "specialist",
            "manager",
            "director",
            "contractor",
            "engineer",
            "developer",
            "designer",
            "team member",
            "agent",
            "people",
            "person",
        ],
        phrases: &[
            "new hire",
            "job offer",
            "increase headcount",
            "reduce headcount",
        ],
    },
    SensitiveRule {
        category: SensitiveCategory::SecurityPolicy,
        verbs: &[
            "change",
            "modify",
            "update",
            "edit",
            "alter",
            "disable",
            "relax",
            "loosen",
            "weaken",
            "lower",
            "reduce",
            "bypass",
            "circumvent",
            "override",
            "skip",
            "remove",
        ],
        objects: &[
            "security policy",
            "security policies",
            "security setting",
            "security rule",
            "approval policy",
            "approval policies",
            "approval requirement",
            "approval rule",
            "access control",
            "permission model",
            "risk level",
            "sandbox",
            "firewall",
            "audit log",
            "emergency stop",
            "guardrail",
        ],
        phrases: &["turn off approval", "without approval", "disable security"],
    },
];

/// What made a task sensitive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SensitiveMatch {
    pub category: SensitiveCategory,
    /// The words that matched, e.g. `grant + admin access`.
    pub evidence: String,
}

/// Whether `word` is `stem` in a regular inflection: the stem itself, or with
/// -s, -es, -d, -ed, -ing (dropping a final e, or turning a final y into ie).
fn inflects(word: &str, stem: &str) -> bool {
    if word == stem {
        return true;
    }
    if let Some(rest) = word.strip_prefix(stem)
        && matches!(rest, "s" | "es" | "d" | "ed" | "ing")
    {
        return true;
    }
    if let Some(base) = stem.strip_suffix('e')
        && let Some(rest) = word.strip_prefix(base)
        && matches!(rest, "ing" | "ed")
    {
        return true;
    }
    if let Some(base) = stem.strip_suffix('y')
        && let Some(rest) = word.strip_prefix(base)
        && matches!(rest, "ies" | "ied")
    {
        return true;
    }
    false
}

/// Whether `haystack` (space-separated words, padded with spaces) contains
/// `phrase` starting at a word boundary. A trailing plural still matches.
fn contains_phrase(haystack: &str, phrase: &str) -> bool {
    haystack.contains(&format!(" {phrase}"))
}

/// Every sensitive category the text falls into, with the matching words.
/// At most one match per category.
pub fn sensitive_matches(text: &str) -> Vec<SensitiveMatch> {
    let mut found: Vec<SensitiveMatch> = Vec::new();
    for sentence in text.split(['.', '!', '?', ';', '\n']) {
        let tokens = words(sentence);
        if tokens.is_empty() {
            continue;
        }
        let padded = format!(" {} ", tokens.join(" "));
        for rule in SENSITIVE_RULES {
            if found.iter().any(|m| m.category == rule.category) {
                continue;
            }
            let phrase = rule.phrases.iter().find(|p| contains_phrase(&padded, p));
            let evidence = if let Some(p) = phrase {
                Some((*p).to_string())
            } else {
                let verb = rule
                    .verbs
                    .iter()
                    .find(|v| tokens.iter().any(|t| inflects(t, v)));
                let object = rule.objects.iter().find(|o| contains_phrase(&padded, o));
                match (verb, object) {
                    (Some(v), Some(o)) => Some(format!("{v} + {o}")),
                    _ => None,
                }
            };
            if let Some(evidence) = evidence {
                found.push(SensitiveMatch {
                    category: rule.category,
                    evidence,
                });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vague_criteria_are_rejected_by_rule() {
        assert_eq!(vague_reason("   "), Some(VagueReason::Empty));
        assert_eq!(vague_reason("..."), Some(VagueReason::Empty));
        for vague in [
            "Works correctly",
            "The feature should work correctly.",
            "It works as expected",
            "Everything is done",
            "Code is high quality",
            "No bugs",
            "The app is user friendly",
            "It must be fast",
            "Meets the requirements",
            "The system",
        ] {
            assert!(
                matches!(vague_reason(vague), Some(VagueReason::VaguePhrase(_))),
                "{vague:?} should be a vague phrase, got {:?}",
                vague_reason(vague)
            );
        }
        assert_eq!(vague_reason("Build passes"), Some(VagueReason::TooShort(2)));
    }

    #[test]
    fn checkable_criteria_pass() {
        for ok in [
            "cargo test -p notes exits with code 0",
            "A note saved on device A appears on device B within 5 seconds",
            "All tests pass",
            "The installer runs on a clean Windows 11 VM without prompts",
            "p95 search latency is below 200 ms for 10,000 notes",
        ] {
            assert_eq!(vague_reason(ok), None, "{ok:?}");
        }
    }

    #[test]
    fn sensitive_actions_are_detected_per_category() {
        let m = sensitive_matches("Grant all employees admin access to the repository");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].category, SensitiveCategory::Permissions);
        assert_eq!(m[0].evidence, "grant + admin access");

        let m = sensitive_matches("Hiring two contractors for the UI work");
        assert_eq!(m[0].category, SensitiveCategory::Staffing);

        let m = sensitive_matches("Disable the sandbox so builds are faster");
        assert_eq!(m[0].category, SensitiveCategory::SecurityPolicy);

        let m = sensitive_matches("Modifies the approval policies. Then recruits a designer.");
        let cats: Vec<_> = m.iter().map(|x| x.category).collect();
        assert!(cats.contains(&SensitiveCategory::SecurityPolicy));
        assert!(cats.contains(&SensitiveCategory::Staffing));
    }

    #[test]
    fn ordinary_work_is_not_sensitive() {
        for text in [
            "Implement the note editor with markdown preview",
            "Add sync conflict resolution. Write tests for the merge function.",
            "Design the settings screen",
            "The address book loads in under a second",
            // Verb and object in different sentences do not combine.
            "Update the README. The sandbox is described in chapter 2.",
        ] {
            assert!(
                sensitive_matches(text).is_empty(),
                "{text:?} -> {:?}",
                sensitive_matches(text)
            );
        }
    }
}
