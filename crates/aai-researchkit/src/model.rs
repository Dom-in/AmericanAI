//! Notebook records, their labels (`Q3`, `S2`, `E7`, `C4`) and input rules.

use crate::error::ResearchError;
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

/// Longest quote excerpt, in characters. Longer excerpts are refused, never
/// cut: a cut quote is no longer the exact words of the source.
pub const MAX_EXCERPT_CHARS: usize = 1500;
/// Longest question or claim text, in characters.
pub const MAX_STATEMENT_CHARS: usize = 1000;
/// Longest title, publisher, location or note, in characters.
pub const MAX_LABEL_CHARS: usize = 500;

/// Per-notebook caps, so one task cannot grow without bound.
pub const MAX_QUESTIONS: i64 = 200;
pub const MAX_SOURCES: i64 = 500;
pub const MAX_QUOTES: i64 = 2000;
pub const MAX_CLAIMS: i64 = 1000;
/// Most quotes one claim may link.
pub const MAX_QUOTES_PER_CLAIM: usize = 20;

macro_rules! text_enum {
    ($(#[$m:meta])* $name:ident { $($variant:ident = $s:literal),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),* }

        impl $name {
            pub const ALL: &'static [&'static str] = &[$($s),*];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),* }
            }

            pub fn parse(s: &str) -> Result<Self, ResearchError> {
                match s.trim().to_ascii_lowercase().as_str() {
                    $($s => Ok(Self::$variant),)*
                    other => Err(ResearchError::invalid(format!(
                        "{other:?} is not one of {:?}", Self::ALL
                    ))),
                }
            }
        }
    };
}

text_enum!(
    /// Where a research question stands.
    QuestionStatus { Open = "open", Answered = "answered", Unresolvable = "unresolvable" }
);
text_enum!(
    /// What kind of publication a source is.
    SourceType { Primary = "primary", OfficialDocs = "official_docs", Secondary = "secondary", Forum = "forum" }
);
text_enum!(
    /// Whether a source could still be reached when it was last checked.
    SourceStatus { Ok = "ok", Dead = "dead" }
);
text_enum!(
    /// How strongly a claim rests on its quotes.
    ClaimKind { Fact = "fact", Inference = "inference", Uncertain = "uncertain" }
);

impl SourceType {
    /// Primary sources and official documentation; the rest only point to evidence.
    pub fn is_primary(self) -> bool {
        matches!(self, Self::Primary | Self::OfficialDocs)
    }
}

/// The kinds of notebook record and their label prefixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Question,
    Source,
    Quote,
    Claim,
}

impl Kind {
    pub fn prefix(self) -> char {
        match self {
            Self::Question => 'Q',
            Self::Source => 'S',
            Self::Quote => 'E',
            Self::Claim => 'C',
        }
    }

    pub fn entity(self) -> &'static str {
        match self {
            Self::Question => "question",
            Self::Source => "source",
            Self::Quote => "quote",
            Self::Claim => "claim",
        }
    }

    /// `"Q3"` for question 3.
    pub fn label(self, seq: i64) -> String {
        format!("{}{seq}", self.prefix())
    }

    /// The number in a label: `"S2"`, `"s2"` and `"2"` are all source 2.
    pub fn parse(self, label: &str) -> Result<i64, ResearchError> {
        let t = label.trim();
        let digits = t
            .strip_prefix(self.prefix())
            .or_else(|| t.strip_prefix(self.prefix().to_ascii_lowercase()))
            .unwrap_or(t);
        match digits.parse::<i64>() {
            Ok(n) if n > 0 && !digits.starts_with('+') => Ok(n),
            _ => Err(ResearchError::invalid(format!(
                "{label:?} is not a {} id like {}",
                self.entity(),
                self.label(1)
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Question {
    pub seq: i64,
    pub text: String,
    pub status: QuestionStatus,
    pub resolution: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Source {
    pub seq: i64,
    pub url: String,
    pub normalized_url: String,
    pub title: String,
    pub publisher: Option<String>,
    pub source_type: SourceType,
    pub reliability_note: Option<String>,
    /// As given: `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    pub published_at: Option<String>,
    pub accessed_at: DateTime<Utc>,
    pub content_hash: Option<String>,
    pub status: SourceStatus,
    /// The earlier source with the same content hash, if any.
    pub duplicate_of: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Quote {
    pub seq: i64,
    pub source_seq: i64,
    /// Untrusted text copied from the source.
    pub excerpt: String,
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Claim {
    pub seq: i64,
    pub text: String,
    pub kind: ClaimKind,
    pub question_seq: Option<i64>,
    pub quote_seqs: Vec<i64>,
}

/// Everything recorded for one task.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Notebook {
    pub questions: Vec<Question>,
    pub sources: Vec<Source>,
    pub quotes: Vec<Quote>,
    pub claims: Vec<Claim>,
}

impl Notebook {
    pub fn source(&self, seq: i64) -> Option<&Source> {
        self.sources.iter().find(|s| s.seq == seq)
    }

    pub fn quote(&self, seq: i64) -> Option<&Quote> {
        self.quotes.iter().find(|q| q.seq == seq)
    }

    pub fn claim(&self, seq: i64) -> Option<&Claim> {
        self.claims.iter().find(|c| c.seq == seq)
    }

    /// Sources a claim rests on, through its quotes, in first-seen order.
    pub fn claim_sources(&self, claim: &Claim) -> Vec<&Source> {
        let mut out: Vec<&Source> = Vec::new();
        for q in claim.quote_seqs.iter().filter_map(|s| self.quote(*s)) {
            if let Some(src) = self.source(q.source_seq)
                && !out.iter().any(|o| o.seq == src.seq)
            {
                out.push(src);
            }
        }
        out
    }

    /// A source's canonical number: the earlier source it duplicates, if any.
    pub fn canonical(&self, seq: i64) -> i64 {
        self.source(seq).and_then(|s| s.duplicate_of).unwrap_or(seq)
    }
}

/// `text` trimmed, without control characters other than newline and tab,
/// and between 1 and `max` characters. `what` names the field in errors.
pub fn clean_text(text: &str, max: usize, what: &str) -> Result<String, ResearchError> {
    let cleaned: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let n = cleaned.chars().count();
    if n == 0 {
        return Err(ResearchError::invalid(format!("{what} must not be empty")));
    }
    if n > max {
        return Err(ResearchError::invalid(format!(
            "{what} is {n} characters; the limit is {max}"
        )));
    }
    Ok(cleaned)
}

/// Like [`clean_text`] for an optional field; empty means absent.
pub fn clean_opt(
    text: Option<&str>,
    max: usize,
    what: &str,
) -> Result<Option<String>, ResearchError> {
    match text.map(str::trim) {
        None | Some("") => Ok(None),
        Some(t) => clean_text(t, max, what).map(Some),
    }
}

/// The last day a partial date (`YYYY`, `YYYY-MM`, `YYYY-MM-DD`) can mean.
pub fn partial_date_end(s: &str) -> Option<NaiveDate> {
    let parts: Vec<&str> = s.trim().split('-').collect();
    let num = |p: &str, len: usize| {
        (p.len() == len && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse::<u32>().ok())
            .flatten()
    };
    let year = i32::try_from(num(parts.first()?, 4)?).ok()?;
    match parts.len() {
        1 => NaiveDate::from_ymd_opt(year, 12, 31),
        2 => {
            let month = num(parts[1], 2)?;
            let next = if month == 12 {
                NaiveDate::from_ymd_opt(year + 1, 1, 1)
            } else {
                NaiveDate::from_ymd_opt(year, month + 1, 1)
            };
            next?.pred_opt()
        }
        3 => NaiveDate::from_ymd_opt(year, num(parts[1], 2)?, num(parts[2], 2)?),
        _ => None,
    }
}

/// An access time: RFC 3339 or a `YYYY-MM-DD` date (midnight UTC).
pub fn parse_accessed(s: &str) -> Result<DateTime<Utc>, ResearchError> {
    let t = s.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(t) {
        return Ok(d.with_timezone(&Utc));
    }
    NaiveDate::parse_from_str(t, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|d| d.and_utc())
        .ok_or_else(|| {
            ResearchError::invalid(format!("accessed_at {t:?} is not YYYY-MM-DD or RFC 3339"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_round_trip() {
        assert_eq!(Kind::Claim.label(4), "C4");
        assert_eq!(Kind::Source.parse("S2").unwrap(), 2);
        assert_eq!(Kind::Source.parse("s2").unwrap(), 2);
        assert_eq!(Kind::Source.parse(" 7 ").unwrap(), 7);
        for bad in ["C2", "S0", "S-1", "S+1", "", "S"] {
            assert!(Kind::Source.parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn enums_parse_strictly() {
        assert_eq!(
            SourceType::parse("Official_Docs").unwrap(),
            SourceType::OfficialDocs
        );
        assert!(SourceType::parse("blog").is_err());
        assert!(!SourceType::Forum.is_primary());
        assert_eq!(ClaimKind::Fact.as_str(), "fact");
    }

    #[test]
    fn partial_dates_end_at_the_latest_day() {
        let d = |y, m, dd| NaiveDate::from_ymd_opt(y, m, dd);
        assert_eq!(partial_date_end("2024"), d(2024, 12, 31));
        assert_eq!(partial_date_end("2024-02"), d(2024, 2, 29));
        assert_eq!(partial_date_end("2024-12"), d(2024, 12, 31));
        assert_eq!(partial_date_end("2024-05-06"), d(2024, 5, 6));
        for bad in ["24", "2024-13", "2024-1-01", "May 2024", "2024-02-30"] {
            assert_eq!(partial_date_end(bad), None, "{bad}");
        }
    }

    #[test]
    fn text_is_cleaned_and_bounded() {
        assert_eq!(clean_text(" a\u{0}b\nc ", 10, "x").unwrap(), "ab\nc");
        assert!(clean_text("   ", 10, "x").is_err());
        assert!(clean_text(&"é".repeat(11), 10, "x").is_err());
        assert_eq!(clean_opt(Some(" "), 10, "x").unwrap(), None);
        assert!(parse_accessed("2026-01-02").is_ok());
        assert!(parse_accessed("2026-01-02T03:04:05Z").is_ok());
        assert!(parse_accessed("yesterday").is_err());
    }
}
