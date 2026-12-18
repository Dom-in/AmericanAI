//! Model family detection from the model id.
//!
//! The family is a label for grouping and filtering, never a gate on which
//! models can be used: an id that matches nothing is family "other" and works
//! like any other model. The rules are data ([`FamilyRule`]), so the table can
//! be extended (or loaded from settings) without code changes.

use serde::{Deserialize, Serialize};

/// Family of ids that match no rule.
pub const OTHER: &str = "other";

/// How one token of the id is matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "text", rename_all = "snake_case")]
pub enum Matcher {
    /// The token starts with the text ("gpt" matches "gpt4o").
    Prefix(String),
    /// The token is the text, or the text followed by a digit or '.'
    /// ("phi" matches "phi3" and "phi", not "phind").
    Stem(String),
    /// The token is exactly the text.
    Exact(String),
}

impl Matcher {
    fn matches(&self, token: &str) -> bool {
        match self {
            Self::Prefix(p) => token.starts_with(p.as_str()),
            Self::Exact(p) => token == p,
            Self::Stem(p) => token.strip_prefix(p.as_str()).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit() || c == '.')
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamilyRule {
    pub family: String,
    pub matchers: Vec<Matcher>,
}

/// Ordered rules: the first rule matching any token wins, so fine-tunes
/// (hermes, nemotron) and distills (deepseek) are listed before the base
/// families whose names they also contain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamilyTable {
    pub rules: Vec<FamilyRule>,
}

/// (family, prefixes, stems, exact tokens).
type Row = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);

const DEFAULT_RULES: &[Row] = &[
    ("hermes", &["hermes"], &[], &[]),
    ("nemotron", &["nemotron"], &[], &[]),
    ("deepseek", &["deepseek"], &[], &[]),
    ("gpt", &["gpt", "chatgpt"], &[], &[]),
    ("claude", &["claude"], &[], &[]),
    ("gemma", &["gemma", "codegemma", "paligemma"], &[], &[]),
    ("gemini", &["gemini"], &[], &[]),
    ("grok", &["grok"], &[], &[]),
    ("qwen", &["qwen", "codeqwen"], &[], &["qwq", "qvq"]),
    (
        "mistral",
        &[
            "mistral",
            "ministral",
            "codestral",
            "mixtral",
            "magistral",
            "devstral",
            "pixtral",
        ],
        &[],
        &[],
    ),
    ("phi", &[], &["phi"], &[]),
    ("glm", &["glm", "chatglm", "codegeex"], &[], &[]),
    ("kimi", &["kimi", "moonshot"], &[], &[]),
    ("minimax", &["minimax"], &[], &[]),
    ("yi", &[], &["yi"], &[]),
    ("command", &["command"], &[], &[]),
    ("granite", &["granite"], &[], &[]),
    ("olmo", &["olmo"], &[], &[]),
    ("falcon", &["falcon"], &[], &[]),
    ("dbrx", &["dbrx"], &[], &[]),
    ("pythia", &["pythia"], &[], &[]),
    ("smollm", &["smollm"], &[], &[]),
    ("solar", &["solar"], &[], &[]),
    (
        "llama",
        &["llama", "codellama", "tinyllama", "llava"],
        &[],
        &[],
    ),
];

impl Default for FamilyTable {
    fn default() -> Self {
        let rules = DEFAULT_RULES
            .iter()
            .map(|(family, prefixes, stems, exact)| FamilyRule {
                family: (*family).to_string(),
                matchers: prefixes
                    .iter()
                    .map(|p| Matcher::Prefix((*p).into()))
                    .chain(stems.iter().map(|s| Matcher::Stem((*s).into())))
                    .chain(exact.iter().map(|e| Matcher::Exact((*e).into())))
                    .collect(),
            })
            .collect();
        Self { rules }
    }
}

impl FamilyTable {
    /// Add rules that are tried before the built-in ones.
    pub fn with_rules_first(mut self, extra: impl IntoIterator<Item = FamilyRule>) -> Self {
        let mut rules: Vec<FamilyRule> = extra.into_iter().collect();
        rules.append(&mut self.rules);
        self.rules = rules;
        self
    }

    /// The family of a model id, or [`OTHER`].
    pub fn detect(&self, model_id: &str) -> String {
        let lower = model_id.to_ascii_lowercase();
        let tokens: Vec<&str> = lower
            .split(|c: char| matches!(c, '-' | '_' | '/' | ':' | ' ' | '@'))
            .filter(|t| !t.is_empty())
            .collect();
        for rule in &self.rules {
            if tokens
                .iter()
                .any(|t| rule.matchers.iter().any(|m| m.matches(t)))
            {
                return rule.family.clone();
            }
        }
        OTHER.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_the_listed_families() {
        let t = FamilyTable::default();
        let cases = [
            ("gpt-4o-mini", "gpt"),
            ("openai/gpt-oss-120b", "gpt"),
            ("claude-sonnet-4-5-20250929", "claude"),
            ("models/gemini-2.5-pro", "gemini"),
            ("gemma3:27b", "gemma"),
            ("grok-4", "grok"),
            ("deepseek-r1-distill-llama-70b", "deepseek"),
            ("meta-llama/Llama-3.3-70B-Instruct", "llama"),
            ("accounts/fireworks/models/llama-v3p1-8b-instruct", "llama"),
            ("codellama:13b", "llama"),
            ("qwen2.5-coder:32b", "qwen"),
            ("qwq-32b", "qwen"),
            ("mistral-large-latest", "mistral"),
            ("ministral-8b-latest", "mistral"),
            ("codestral-2501", "mistral"),
            ("mistralai/Mixtral-8x7B-Instruct-v0.1", "mistral"),
            ("phi3:mini", "phi"),
            ("microsoft/phi-4", "phi"),
            ("nvidia/llama-3.1-nemotron-70b-instruct", "nemotron"),
            ("glm-4.6", "glm"),
            ("THUDM/chatglm3-6b", "glm"),
            ("moonshotai/kimi-k2-instruct", "kimi"),
            ("MiniMax-M1", "minimax"),
            ("01-ai/yi-34b-chat", "yi"),
            ("command-r-plus", "command"),
            ("ibm/granite-3.1-8b", "granite"),
            ("allenai/olmo-2-13b", "olmo"),
            ("tiiuae/falcon-180b", "falcon"),
            ("databricks/dbrx-instruct", "dbrx"),
            ("EleutherAI/pythia-12b", "pythia"),
            ("HuggingFaceTB/SmolLM2-1.7B", "smollm"),
            ("NousResearch/Hermes-3-Llama-3.1-8B", "hermes"),
            ("upstage/solar-10.7b", "solar"),
        ];
        for (id, fam) in cases {
            assert_eq!(t.detect(id), fam, "{id}");
        }
    }

    #[test]
    fn unknown_ids_are_other_and_short_stems_do_not_overmatch() {
        let t = FamilyTable::default();
        for id in [
            "o3-mini",
            "phind-codellama-34b",
            "mock-fast",
            "",
            "sonar-pro",
            "yield-1",
        ] {
            let f = t.detect(id);
            assert!(f == OTHER || f == "llama", "{id} -> {f}");
        }
        assert_eq!(t.detect("phind-v2"), OTHER);
        assert_eq!(t.detect("yield-1"), OTHER);
    }

    #[test]
    fn the_table_is_extendable_and_serialisable() {
        let t = FamilyTable::default().with_rules_first([FamilyRule {
            family: "sonar".into(),
            matchers: vec![Matcher::Prefix("sonar".into())],
        }]);
        assert_eq!(t.detect("sonar-pro"), "sonar");
        let json = serde_json::to_string(&t).unwrap();
        let back: FamilyTable = serde_json::from_str(&json).unwrap();
        assert_eq!(back, t);
    }
}
