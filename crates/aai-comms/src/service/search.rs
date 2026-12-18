//! Message search.
//!
//! Text matching uses the SQLite FTS5 index maintained by triggers. If the
//! index is missing (an SQLite build without FTS5) the service falls back to
//! substring matching with LIKE; [`CommsService::search_backend`] reports which
//! one is in effect.
//!
//! User text is never passed to FTS5 as query syntax: it is split into terms
//! and each term is quoted, so quotes, parentheses and operators such as
//! `AND`/`NEAR`/`*` are matched literally or ignored, never interpreted.

use super::CommsService;
use super::messages::{MESSAGE_SELECT, message_from_row};
use crate::error::CommsResult;
use crate::message::{Message, MessageKind};
use crate::participant::Participant;
use aai_core::id::ChannelId;
use aai_storage::ts;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchBackend {
    /// SQLite FTS5: word and word-prefix matching, diacritics folded.
    Fts5,
    /// Case-insensitive substring matching.
    Like,
}

#[derive(Debug, Clone, Default)]
pub struct SearchQuery {
    /// Words that must all occur (each matches as a word prefix). Empty text
    /// with at least one filter lists by filter alone.
    pub text: String,
    pub channel: Option<ChannelId>,
    pub author: Option<Participant>,
    /// Keep only these kinds; empty keeps all.
    pub kinds: Vec<MessageKind>,
    /// Inclusive lower bound on `created_at`.
    pub from: Option<DateTime<Utc>>,
    /// Exclusive upper bound on `created_at`.
    pub to: Option<DateTime<Utc>>,
    /// Clamped to 1..=200; `0` means 50.
    pub limit: u32,
}

impl SearchQuery {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// Longest query we tokenise; anything beyond is ignored.
const MAX_QUERY_CHARS: usize = 512;
const MAX_TERMS: usize = 16;

/// Split user text into searchable terms: whitespace separated, keeping only
/// terms that contain something a tokenizer would index.
pub(crate) fn search_terms(text: &str) -> Vec<String> {
    let bounded: String = text.chars().take(MAX_QUERY_CHARS).collect();
    bounded
        .split_whitespace()
        .map(|t| t.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .take(MAX_TERMS)
        .collect()
}

/// Render terms as an FTS5 query in which every term is a quoted prefix
/// phrase. Inside FTS5 double quotes the only special character is the double
/// quote itself, escaped by doubling.
pub(crate) fn fts_match_expression(terms: &[String]) -> String {
    terms
        .iter()
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Escape LIKE wildcards so user text matches literally.
pub(crate) fn like_pattern(term: &str) -> String {
    let mut out = String::with_capacity(term.len() + 2);
    out.push('%');
    for c in term.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

impl CommsService {
    /// Which text matcher searches use. Detected once per service.
    pub async fn search_backend(&self) -> CommsResult<SearchBackend> {
        if self.config().force_like_search {
            return Ok(SearchBackend::Like);
        }
        let pool = self.pool().clone();
        let available = self
            .fts_cell()
            .get_or_try_init(|| async move {
                let row = sqlx::query("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'comms_messages_fts'").fetch_optional(&pool).await?;
                if row.is_none() {
                    tracing::warn!("FTS5 message index is missing; message search falls back to LIKE");
                }
                Ok::<bool, sqlx::Error>(row.is_some())
            })
            .await?;
        Ok(if *available {
            SearchBackend::Fts5
        } else {
            SearchBackend::Like
        })
    }

    /// Search live messages the reader is allowed to see, newest first.
    ///
    /// Employees see matches from channels they are members of and from the
    /// task discussions of their own company (a discussion recorded without a
    /// company is not searchable by employees); the owner and the system see
    /// everything. A query with no
    /// usable terms and no filters returns nothing rather than everything.
    pub async fn search(
        &self,
        reader: Participant,
        query: &SearchQuery,
    ) -> CommsResult<Vec<Message>> {
        let terms = search_terms(&query.text);
        let has_filter = query.channel.is_some()
            || query.author.is_some()
            || !query.kinds.is_empty()
            || query.from.is_some()
            || query.to.is_some();
        if terms.is_empty() && !has_filter {
            return Ok(Vec::new());
        }
        let backend = self.search_backend().await?;

        // The statement is assembled from constant fragments only; every
        // value, including each search term, is bound.
        let mut sql = format!("{MESSAGE_SELECT} WHERE m.deleted_at IS NULL");
        let mut binds: Vec<String> = Vec::new();
        if !terms.is_empty() {
            match backend {
                SearchBackend::Fts5 => {
                    sql.push_str(" AND m.seq IN (SELECT rowid FROM comms_messages_fts WHERE comms_messages_fts MATCH ?)");
                    binds.push(fts_match_expression(&terms));
                }
                SearchBackend::Like => {
                    for term in &terms {
                        sql.push_str(" AND m.body LIKE ? ESCAPE '\\'");
                        binds.push(like_pattern(term));
                    }
                }
            }
        }
        if let Some(channel) = query.channel {
            sql.push_str(" AND m.channel_id = ?");
            binds.push(channel.to_string());
        }
        if let Some(author) = query.author {
            sql.push_str(" AND m.author = ?");
            binds.push(author.key());
        }
        if !query.kinds.is_empty() {
            sql.push_str(" AND m.kind IN (");
            sql.push_str(&vec!["?"; query.kinds.len()].join(", "));
            sql.push(')');
            binds.extend(query.kinds.iter().map(|k| k.as_str().to_string()));
        }
        if let Some(from) = query.from {
            sql.push_str(" AND m.created_at >= ?");
            binds.push(ts(from));
        }
        if let Some(to) = query.to {
            sql.push_str(" AND m.created_at < ?");
            binds.push(ts(to));
        }
        if let Participant::Employee(employee) = reader {
            // Member channels, plus the task discussions of the employee's own
            // company (task discussions are reached by company, never by a
            // membership left over from an earlier policy).
            sql.push_str(
                " AND EXISTS (SELECT 1 FROM comms_channels c WHERE c.id = m.channel_id AND \
                 ((c.kind = 'task' AND c.company_id = ?) \
                  OR (c.kind <> 'task' AND EXISTS (SELECT 1 FROM comms_members mb WHERE mb.channel_id = c.id AND mb.participant = ?))))",
            );
            // An employee of no known company matches no task discussion.
            binds.push(
                self.employee_company(employee)
                    .await?
                    .map(|c| c.to_string())
                    .unwrap_or_default(),
            );
            binds.push(reader.key());
        }
        sql.push_str(" ORDER BY m.seq DESC LIMIT ?");
        let limit = if query.limit == 0 {
            50
        } else {
            query.limit.min(200)
        };

        let mut q = sqlx::query(sqlx::AssertSqlSafe(sql));
        for value in binds {
            q = q.bind(value);
        }
        let rows = q.bind(i64::from(limit)).fetch_all(self.pool()).await?;
        rows.iter().map(message_from_row).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_drop_pure_punctuation_and_control_characters() {
        assert_eq!(
            search_terms("  hello   \"world\"  ()  *  - "),
            vec!["hello".to_string(), "\"world\"".to_string()]
        );
        assert_eq!(search_terms("a\u{0}b"), vec!["ab".to_string()]);
        assert!(search_terms("\"\" ** (( ))").is_empty());
    }

    #[test]
    fn every_term_is_quoted_so_operators_are_literal() {
        let expr = fts_match_expression(&search_terms("deploy AND NOT \"prod\" NEAR(x) col:val"));
        assert_eq!(
            expr,
            "\"deploy\"* \"AND\"* \"NOT\"* \"\"\"prod\"\"\"* \"NEAR(x)\"* \"col:val\"*"
        );
    }

    #[test]
    fn like_patterns_escape_wildcards() {
        assert_eq!(like_pattern("100%_done\\"), "%100\\%\\_done\\\\%");
    }

    #[test]
    fn long_queries_are_bounded() {
        let many = "word ".repeat(1000);
        assert!(search_terms(&many).len() <= MAX_TERMS);
    }
}
