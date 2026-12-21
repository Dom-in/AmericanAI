//! GitHub's review and review comment lists, and reading all their pages.

use crate::api::{Fetched, GitHubApi};
use crate::error::{CiError, CiResult};
use chrono::{DateTime, Utc};
use serde_json::Value;

const PER_PAGE: usize = 100;
/// Pages read of one list (1000 entries).
const MAX_PAGES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommentKind {
    /// On a line or file of the diff.
    Inline,
    /// The summary text of a review.
    Review,
}

impl CommentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inline => "inline",
            Self::Review => "review",
        }
    }
}

/// One comment. Everything but the ids and `author` is text someone typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    pub kind: CommentKind,
    pub id: u64,
    /// The author's login now; what is checked is `author_id`.
    pub author: String,
    pub author_id: i64,
    pub body: String,
    pub path: Option<String>,
    pub line: Option<u64>,
    /// The part of the diff the comment is on.
    pub hunk: Option<String>,
    pub created_at: DateTime<Utc>,
    /// The review an inline comment belongs to.
    pub review_id: Option<u64>,
}

/// An approving review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub id: u64,
    /// The author's login now; what is checked is `author_id`.
    pub author: String,
    pub author_id: i64,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reviews {
    pub comments: Vec<ReviewComment>,
    pub approvals: Vec<Approval>,
    /// Reviews their author has not submitted yet. GitHub shows them only to
    /// the author, which can be the account this app uses.
    pub drafts: Vec<u64>,
}

/// Every entry of a list, and the ETag that stands for all of it (only when
/// one page held everything). `None`: unchanged since `etag`.
pub async fn fetch_list(
    api: &dyn GitHubApi,
    path: &str,
    etag: Option<&str>,
) -> CiResult<Option<(Vec<Value>, Option<String>)>> {
    let mut all = Vec::new();
    for page in 1..=MAX_PAGES {
        let url = format!("{path}?per_page={PER_PAGE}&page={page}");
        let cond = if page == 1 { etag } else { None };
        let (json, tag) = match api.get_json(&url, cond).await? {
            Fetched::NotModified if page == 1 => return Ok(None),
            Fetched::NotModified => return Err(CiError::Decode("unexpected 304".into())),
            Fetched::Fresh { json, etag } => (json, etag),
        };
        let Value::Array(items) = json else {
            return Err(CiError::Decode("expected a list".into()));
        };
        let full = items.len() >= PER_PAGE;
        all.extend(items);
        if !full {
            return Ok(Some((all, tag.filter(|_| page == 1))));
        }
    }
    // Reading only part would silently miss the newest comments.
    Err(CiError::Decode(format!(
        "the pull request has {} or more review entries; they are not read",
        PER_PAGE * MAX_PAGES
    )))
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

/// Login and id of who wrote an entry; a deleted account has neither.
fn author(v: &Value) -> Option<(String, i64)> {
    Some((text(&v["user"]["login"])?, v["user"]["id"].as_i64()?))
}

fn id(v: &Value) -> CiResult<u64> {
    v["id"]
        .as_u64()
        .filter(|id| i64::try_from(*id).is_ok())
        .ok_or_else(|| CiError::Decode("a review entry without an id".into()))
}

fn time(v: &Value) -> CiResult<DateTime<Utc>> {
    v.as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| CiError::Decode("a review entry without a valid time".into()))
}

/// `GET /pulls/{n}/reviews`. A deleted account has no author: skipped, since
/// nobody can vouch for it. The text of an approval or a dismissed review is
/// not a request for a change.
pub fn parse_reviews(items: &[Value]) -> CiResult<Reviews> {
    let mut out = Reviews::default();
    for v in items {
        let id = id(v)?;
        let state = v["state"].as_str().unwrap_or("").to_ascii_uppercase();
        if state == "PENDING" {
            out.drafts.push(id);
            continue;
        }
        let Some((author, author_id)) = author(v) else {
            continue;
        };
        match state.as_str() {
            "APPROVED" => out.approvals.push(Approval {
                id,
                author,
                author_id,
                at: time(&v["submitted_at"])?,
            }),
            "COMMENTED" | "CHANGES_REQUESTED" => {
                if let Some(body) = text(&v["body"]) {
                    out.comments.push(ReviewComment {
                        kind: CommentKind::Review,
                        id,
                        author,
                        author_id,
                        body,
                        path: None,
                        line: None,
                        hunk: None,
                        created_at: time(&v["submitted_at"])?,
                        review_id: None,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// `GET /pulls/{n}/comments`.
pub fn parse_inline(items: &[Value]) -> CiResult<Vec<ReviewComment>> {
    let mut out = Vec::new();
    for v in items {
        let (Some((author, author_id)), Some(body)) = (author(v), text(&v["body"])) else {
            continue;
        };
        out.push(ReviewComment {
            kind: CommentKind::Inline,
            id: id(v)?,
            author,
            author_id,
            body,
            path: text(&v["path"]),
            line: v["line"].as_u64().or_else(|| v["original_line"].as_u64()),
            hunk: text(&v["diff_hunk"]),
            created_at: time(&v["created_at"])?,
            review_id: v["pull_request_review_id"].as_u64(),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reviews_split_into_comments_approvals_and_drafts() {
        let at = "2026-12-20T10:00:00Z";
        let r = parse_reviews(&[
            json!({"id": 1, "user": {"login": "ann", "id": 1}, "state": "CHANGES_REQUESTED", "body": "fix it", "submitted_at": at}),
            json!({"id": 2, "user": {"login": "ann", "id": 1}, "state": "COMMENTED", "body": "", "submitted_at": at}),
            json!({"id": 3, "user": {"login": "ann", "id": 1}, "state": "APPROVED", "body": "nice", "submitted_at": at}),
            json!({"id": 4, "user": {"login": "ann", "id": 1}, "state": "PENDING", "body": "draft"}),
            json!({"id": 5, "user": null, "state": "COMMENTED", "body": "ghost", "submitted_at": at}),
            json!({"id": 6, "user": {"login": "ann", "id": 1}, "state": "DISMISSED", "body": "old", "submitted_at": at}),
        ])
        .unwrap();
        assert_eq!(r.comments.iter().map(|c| c.id).collect::<Vec<_>>(), [1]);
        assert_eq!(r.approvals.iter().map(|a| a.id).collect::<Vec<_>>(), [3]);
        assert_eq!(r.drafts, [4]);
        assert!(parse_reviews(&[json!({"state": "COMMENTED"})]).is_err());
    }

    #[test]
    fn an_outdated_inline_comment_keeps_its_original_line() {
        let c = parse_inline(&[json!({
            "id": 9, "user": {"login": "ann", "id": 1}, "body": "typo", "path": "a.rs", "line": null,
            "original_line": 7, "diff_hunk": "@@", "created_at": "2026-12-20T10:00:00Z",
            "pull_request_review_id": 4
        })])
        .unwrap();
        assert_eq!((c[0].line, c[0].review_id), (Some(7), Some(4)));
    }
}
