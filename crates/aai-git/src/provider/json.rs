//! JSON decoding shared by the REST providers. GitHub and Forgejo answer
//! with the same shapes for users, repositories, issues, comments, pull
//! requests and releases (Forgejo's API follows GitHub's field names), so
//! one decoder serves both; what differs stays in each provider.

use super::http::{ApiClient, ApiResponse, enc};
use super::types::*;
use crate::error::{GitError, GitResult};
use crate::untrusted::Untrusted;
use chrono::{DateTime, Utc};
use serde_json::Value;

/// Upper bound on pages fetched by methods that paginate internally.
const MAX_INTERNAL_PAGES: usize = 10;

/// `/repos/{owner}/{name}`, the same on both APIs.
pub(crate) fn repo_path(repo: &RepoRef) -> String {
    format!("/repos/{}/{}", enc(&repo.owner), enc(&repo.name))
}

/// Where a list starts: the cursor of a previous page, or the first page.
pub(crate) fn start(cursor: Option<&PageCursor>, first: String) -> String {
    cursor.map(|c| c.0.clone()).unwrap_or(first)
}

/// Follow `next` links up to a bound, for lists that are needed whole.
pub(crate) async fn all_pages<T>(
    api: &ApiClient,
    first: String,
    items_key: Option<&str>,
    parse: fn(&Value) -> GitResult<T>,
) -> GitResult<Vec<T>> {
    let mut out = Vec::new();
    let mut url = Some(first);
    for _ in 0..MAX_INTERNAL_PAGES {
        let Some(u) = url.take() else { break };
        let resp = api.get(&u).await?;
        let list = match items_key {
            Some(k) => &resp.json[k],
            None => &resp.json,
        };
        for v in array(list)? {
            out.push(parse(v)?);
        }
        url = resp.next;
    }
    Ok(out)
}

pub(crate) fn missing(field: &str) -> GitError {
    GitError::Decode(format!("missing or invalid field `{field}`"))
}

pub(crate) fn array(v: &Value) -> GitResult<&Vec<Value>> {
    v.as_array()
        .ok_or_else(|| GitError::Decode("expected a JSON array".into()))
}

pub(crate) fn str_of(v: &Value, field: &str) -> GitResult<String> {
    v[field]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| missing(field))
}

pub(crate) fn opt_str(v: &Value, field: &str) -> Option<String> {
    v[field].as_str().map(str::to_string)
}

pub(crate) fn u64_of(v: &Value, field: &str) -> GitResult<u64> {
    v[field].as_u64().ok_or_else(|| missing(field))
}

pub(crate) fn flag(v: &Value, field: &str) -> bool {
    v[field].as_bool().unwrap_or(false)
}

pub(crate) fn opt_time(v: &Value, field: &str) -> GitResult<Option<DateTime<Utc>>> {
    match v[field].as_str() {
        None => Ok(None),
        Some(s) => DateTime::parse_from_rfc3339(s)
            .map(|d| Some(d.with_timezone(&Utc)))
            .map_err(|_| missing(field)),
    }
}

pub(crate) fn time_of(v: &Value, field: &str) -> GitResult<DateTime<Utc>> {
    opt_time(v, field)?.ok_or_else(|| missing(field))
}

/// Free text from the provider: empty when absent, always marked untrusted.
pub(crate) fn untrusted(v: &Value, field: &str) -> Untrusted<String> {
    Untrusted::new(v[field].as_str().unwrap_or_default().to_string())
}

pub(crate) fn names(v: &Value, key: &str) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x[key].as_str().or_else(|| x.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn to_page<T>(
    resp: &ApiResponse,
    parse: fn(&Value) -> GitResult<T>,
) -> GitResult<Page<T>> {
    let items = array(&resp.json)?
        .iter()
        .map(parse)
        .collect::<GitResult<Vec<T>>>()?;
    Ok(Page {
        items,
        next: resp.next.clone().map(PageCursor),
    })
}

pub(crate) fn parse_user(v: &Value) -> GitResult<ProviderUser> {
    Ok(ProviderUser {
        login: str_of(v, "login")?,
        id: u64_of(v, "id")?,
        name: opt_str(v, "name"),
    })
}

pub(crate) fn parse_repo(v: &Value) -> GitResult<Repository> {
    Ok(Repository {
        owner: str_of(&v["owner"], "login")?,
        name: str_of(v, "name")?,
        full_name: str_of(v, "full_name")?,
        private: flag(v, "private"),
        default_branch: opt_str(v, "default_branch").unwrap_or_else(|| "main".to_string()),
        description: v["description"]
            .as_str()
            .map(|s| Untrusted::new(s.to_string())),
        html_url: opt_str(v, "html_url").unwrap_or_default(),
        clone_url: opt_str(v, "clone_url").unwrap_or_default(),
        archived: flag(v, "archived"),
        fork: flag(v, "fork"),
        can_push: flag(&v["permissions"], "push"),
        can_admin: flag(&v["permissions"], "admin"),
    })
}

pub(crate) fn parse_issue(v: &Value) -> GitResult<Issue> {
    Ok(Issue {
        number: u64_of(v, "number")?,
        title: untrusted(v, "title"),
        body: untrusted(v, "body"),
        state: if v["state"].as_str() == Some("closed") {
            IssueState::Closed
        } else {
            IssueState::Open
        },
        labels: names(&v["labels"], "name"),
        assignees: names(&v["assignees"], "login"),
        author: opt_str(&v["user"], "login").unwrap_or_default(),
        html_url: opt_str(v, "html_url").unwrap_or_default(),
        comments: v["comments"].as_u64().unwrap_or(0) as u32,
        created_at: time_of(v, "created_at")?,
        updated_at: time_of(v, "updated_at")?,
        closed_at: opt_time(v, "closed_at")?,
        is_pull_request: v.get("pull_request").is_some_and(|p| !p.is_null()),
    })
}

pub(crate) fn parse_comment(v: &Value) -> GitResult<IssueComment> {
    Ok(IssueComment {
        id: u64_of(v, "id")?,
        author: opt_str(&v["user"], "login").unwrap_or_default(),
        body: untrusted(v, "body"),
        html_url: opt_str(v, "html_url").unwrap_or_default(),
        created_at: time_of(v, "created_at")?,
    })
}

pub(crate) fn parse_pull(v: &Value) -> GitResult<PullRequest> {
    let merged_at = opt_time(v, "merged_at")?;
    let state = if merged_at.is_some() || flag(v, "merged") {
        PullState::Merged
    } else if v["state"].as_str() == Some("closed") {
        PullState::Closed
    } else {
        PullState::Open
    };
    Ok(PullRequest {
        number: u64_of(v, "number")?,
        title: untrusted(v, "title"),
        body: untrusted(v, "body"),
        state,
        draft: flag(v, "draft"),
        head_ref: str_of(&v["head"], "ref")?,
        head_sha: str_of(&v["head"], "sha")?,
        base_ref: str_of(&v["base"], "ref")?,
        author: opt_str(&v["user"], "login").unwrap_or_default(),
        html_url: opt_str(v, "html_url").unwrap_or_default(),
        labels: names(&v["labels"], "name"),
        requested_reviewers: names(&v["requested_reviewers"], "login"),
        mergeable: v["mergeable"].as_bool(),
        mergeable_state: opt_str(v, "mergeable_state"),
        merge_commit_sha: opt_str(v, "merge_commit_sha"),
        created_at: time_of(v, "created_at")?,
        updated_at: time_of(v, "updated_at")?,
        merged_at,
    })
}

pub(crate) fn parse_release(v: &Value) -> GitResult<Release> {
    Ok(Release {
        id: u64_of(v, "id")?,
        tag_name: str_of(v, "tag_name")?,
        name: opt_str(v, "name"),
        body: untrusted(v, "body"),
        draft: flag(v, "draft"),
        prerelease: flag(v, "prerelease"),
        html_url: opt_str(v, "html_url").unwrap_or_default(),
        created_at: time_of(v, "created_at")?,
        published_at: opt_time(v, "published_at")?,
    })
}
