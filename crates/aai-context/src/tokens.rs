//! Token counting.
//!
//! Every number this module produces says where it came from: an
//! [`CountSource::Estimate`] from the character heuristic, or an
//! [`CountSource::Exact`] count from a provider tokenizer or count endpoint
//! plugged in through [`ExactCounter`]. Estimates are for budgeting only and
//! are never shown as measurements.

use aai_gateway::{ChatRequest, ContentPart, Message, ToolSpec};
use serde::{Deserialize, Serialize};
use std::ops::Add;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CountSource {
    /// Character heuristic. Typically within about 25% of real counts for
    /// English prose and code; worse for unusual scripts.
    Estimate,
    /// From the provider's tokenizer or count endpoint.
    Exact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenCount {
    pub tokens: u32,
    pub source: CountSource,
}

impl TokenCount {
    pub fn estimate(tokens: u32) -> Self {
        Self {
            tokens,
            source: CountSource::Estimate,
        }
    }
    pub fn exact(tokens: u32) -> Self {
        Self {
            tokens,
            source: CountSource::Exact,
        }
    }
}

impl Add for TokenCount {
    type Output = TokenCount;

    /// Sum; the result is exact only when both parts are.
    fn add(self, other: TokenCount) -> TokenCount {
        let source = if self.source == CountSource::Exact && other.source == CountSource::Exact {
            CountSource::Exact
        } else {
            CountSource::Estimate
        };
        TokenCount {
            tokens: self.tokens.saturating_add(other.tokens),
            source,
        }
    }
}

/// Counts tokens for the parts of a request.
///
/// Only [`TokenCounter::count_text`] is required; the rest have defaults
/// built on it, with small per-message and per-tool framing allowances.
pub trait TokenCounter: Send + Sync {
    fn count_text(&self, text: &str) -> TokenCount;

    /// Tokens charged for one image. Unknown in general, so conservative.
    fn image_tokens(&self) -> TokenCount {
        TokenCount::estimate(1_600)
    }

    fn count_message(&self, m: &Message) -> TokenCount {
        let mut total = TokenCount::estimate(MESSAGE_OVERHEAD);
        for p in &m.content {
            let c = match p {
                ContentPart::Text { text } => self.count_text(text),
                ContentPart::Image { .. } => self.image_tokens(),
                ContentPart::ToolCall {
                    id,
                    name,
                    arguments,
                } => self
                    .count_text(name)
                    .add(self.count_text(id))
                    .add(self.count_text(&arguments.to_string())),
                ContentPart::ToolResult {
                    call_id, content, ..
                } => self.count_text(call_id).add(self.count_text(content)),
            };
            total = total.add(c);
        }
        total
    }

    fn count_messages(&self, ms: &[Message]) -> TokenCount {
        ms.iter()
            .fold(TokenCount::estimate(0), |a, m| a.add(self.count_message(m)))
    }

    fn count_tool(&self, t: &ToolSpec) -> TokenCount {
        TokenCount::estimate(TOOL_OVERHEAD)
            .add(self.count_text(&t.name))
            .add(self.count_text(&t.description))
            .add(self.count_text(&t.input_schema.to_string()))
    }

    fn count_tools(&self, ts: &[ToolSpec]) -> TokenCount {
        ts.iter()
            .fold(TokenCount::estimate(0), |a, t| a.add(self.count_tool(t)))
    }

    fn count_request(&self, r: &ChatRequest) -> TokenCount {
        let sys = r
            .system
            .as_deref()
            .map_or(TokenCount::estimate(0), |s| self.count_text(s));
        sys.add(self.count_messages(&r.messages))
            .add(self.count_tools(&r.tools))
    }
}

/// Framing tokens per message (role markers, separators). An allowance.
pub const MESSAGE_OVERHEAD: u32 = 4;
/// Framing tokens per tool definition. An allowance.
pub const TOOL_OVERHEAD: u32 = 8;

/// The default estimator: weights per character class, in 1/24 token.
///
/// - ASCII letters and digits: 1/4 token each (English and code average
///   about four characters per token);
/// - ASCII punctuation: 1/2 token (code punctuation often stands alone);
/// - whitespace: 1/8 token (indentation runs merge);
/// - two-byte UTF-8 (Latin accents, Greek, Cyrillic, Hebrew, Arabic): ~0.42;
/// - CJK, kana and Hangul: 1 token each;
/// - other three-byte characters: 2/3 token;
/// - four-byte characters (emoji, rare scripts): 2 tokens.
#[derive(Debug, Clone, Copy, Default)]
pub struct HeuristicCounter;

const UNITS: u64 = 24;

fn char_units(c: char) -> u64 {
    match c {
        'a'..='z' | 'A'..='Z' | '0'..='9' => 6,
        ' ' | '\t' | '\n' | '\r' => 3,
        c if c.is_ascii() => 12,
        '\u{3040}'..='\u{30ff}'
        | '\u{3400}'..='\u{4dbf}'
        | '\u{4e00}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7af}'
        | '\u{f900}'..='\u{faff}' => 24,
        c if c.len_utf8() == 2 => 10,
        c if c.len_utf8() == 3 => 16,
        _ => 48,
    }
}

impl HeuristicCounter {
    /// Estimated tokens for `text`, rounded up.
    pub fn estimate(text: &str) -> u32 {
        let units: u64 = text.chars().map(char_units).sum();
        u32::try_from(units.div_ceil(UNITS)).unwrap_or(u32::MAX)
    }
}

impl TokenCounter for HeuristicCounter {
    fn count_text(&self, text: &str) -> TokenCount {
        TokenCount::estimate(Self::estimate(text))
    }
}

/// A provider's real tokenizer or count endpoint (already fetched; this
/// crate makes no calls). Return `None` when it cannot count this text.
pub trait ExactCounter: Send + Sync {
    fn count_exact(&self, text: &str) -> Option<u32>;
}

impl<F> ExactCounter for F
where
    F: Fn(&str) -> Option<u32> + Send + Sync,
{
    fn count_exact(&self, text: &str) -> Option<u32> {
        self(text)
    }
}

/// Uses an [`ExactCounter`] where it answers and the heuristic otherwise.
pub struct PluggedCounter<E> {
    pub exact: E,
    pub fallback: HeuristicCounter,
}

impl<E: ExactCounter> PluggedCounter<E> {
    pub fn new(exact: E) -> Self {
        Self {
            exact,
            fallback: HeuristicCounter,
        }
    }
}

impl<E: ExactCounter> TokenCounter for PluggedCounter<E> {
    fn count_text(&self, text: &str) -> TokenCount {
        match self.exact.count_exact(text) {
            Some(n) => TokenCount::exact(n),
            None => self.fallback.count_text(text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_about_four_chars_per_token() {
        let t = "the quick brown fox jumps over the lazy dog ".repeat(10);
        let n = HeuristicCounter::estimate(&t);
        let chars = t.len() as u32;
        assert!(n > chars / 6 && n < chars / 3, "{n} for {chars} chars");
    }

    #[test]
    fn cjk_counts_more_per_char_than_ascii() {
        assert!(HeuristicCounter::estimate("漢字漢字") > HeuristicCounter::estimate("abcd"));
        assert_eq!(HeuristicCounter::estimate("漢字"), 2);
        assert_eq!(HeuristicCounter::estimate(""), 0);
    }

    #[test]
    fn estimate_is_monotonic_under_append() {
        let mut s = String::new();
        let mut last = 0;
        for c in "fn main() { println!(\"héllo 世界 🎉\"); }".chars() {
            s.push(c);
            let n = HeuristicCounter::estimate(&s);
            assert!(n >= last);
            last = n;
        }
    }

    #[test]
    fn plugged_counter_prefers_exact_and_falls_back() {
        let c = PluggedCounter::new(|t: &str| (t == "known").then_some(42));
        assert_eq!(c.count_text("known"), TokenCount::exact(42));
        assert_eq!(c.count_text("other").source, CountSource::Estimate);
        // Message totals include an allowance, so they are estimates.
        let m = Message::user("known");
        assert_eq!(c.count_message(&m).source, CountSource::Estimate);
    }
}
