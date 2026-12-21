//! GitHub REST API implementation of [`GitProvider`].
//!
//! Works against github.com (`https://api.github.com`) and GitHub Enterprise
//! Server (`https://<host>/api/v3`). Requests pin the REST API version.
//!
//! Authentication today: a personal access token (classic or fine-grained),
//! sent as `Authorization: Bearer`. GitHub App installation tokens and OAuth
//! device-flow tokens are bearer tokens too, so they will reuse this client
//! unchanged once the flows that obtain them exist (see `accounts::AuthKind`).

use super::GitProvider;
use super::http::{ApiClient, ApiResponse, enc, query};
use super::types::*;
use crate::error::{GitError, GitResult};
use crate::service::{RightState, TokenRight};
use crate::untrusted::Untrusted;
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use reqwest::Method;
use serde_json::{Value, json};

const API_VERSION: &str = "2022-11-28";
/// Upper bound on pages fetched by methods that paginate internally.
const MAX_INTERNAL_PAGES: usize = 10;

pub struct GitHubProvider {
    api: ApiClient,
}

impl GitHubProvider {
    /// `base_url`: `https://api.github.com`, or `https://<host>/api/v3` for Enterprise Server.
    pub fn new(base_url: &str, token: &str) -> GitResult<Self> {
        Self::with_client(super::http::client()?, base_url, token)
    }

    pub(crate) fn with_client(
        http: reqwest::Client,
        base_url: &str,
        token: &str,
    ) -> GitResult<Self> {
        if token.trim().is_empty() {
            return Err(GitError::MissingCredential("empty access token".into()));
        }
        let api = ApiClient::new(
            http,
            base_url,
            &format!("Bearer {}", token.trim()),
            &[
                ("accept", "application/vnd.github+json"),
                ("x-github-api-version", API_VERSION),
            ],
        )?;
        Ok(Self { api })
    }

    fn repo_path(repo: &RepoRef) -> String {
        format!("/repos/{}/{}", enc(&repo.owner), enc(&repo.name))
    }

    fn start(cursor: Option<&PageCursor>, first: String) -> String {
        cursor.map(|c| c.0.clone()).unwrap_or(first)
    }

    async fn page<T>(&self, url: &str, parse: fn(&Value) -> GitResult<T>) -> GitResult<Page<T>> {
        let resp = self.api.get(url).await?;
        to_page(&resp, parse)
    }

    /// The check runs GitHub Actions made for a commit, read as the jobs of
    /// its workflow runs (a job's check run carries its name and result).
    async fn actions_checks(&self, repo: &RepoRef, head_sha: &str) -> GitResult<Vec<Check>> {
        let base = Self::repo_path(repo);
        let runs = self
            .all(
                format!(
                    "{base}/actions/runs?head_sha={}&per_page=100",
                    enc(head_sha)
                ),
                Some("workflow_runs"),
                |v| Ok(v.clone()),
            )
            .await?;
        let mut out = Vec::new();
        for run in runs.iter().filter(|r| r["head_sha"] == head_sha) {
            let id = u64_of(run, "id")?;
            let jobs = self
                .all(
                    format!("{base}/actions/runs/{id}/jobs?filter=latest&per_page=100"),
                    Some("jobs"),
                    parse_check_run,
                )
                .await?;
            // The run itself counts unless it went well: it can fail or wait
            // without any job that says so.
            let state = check_state(run);
            if jobs.is_empty() || matches!(state, CheckState::Failure | CheckState::Pending) {
                out.push(Check {
                    name: opt_str(run, "name").unwrap_or_else(|| format!("workflow run {id}")),
                    // Without a job there is no result to count as passed.
                    state: match state {
                        CheckState::Success => CheckState::Neutral,
                        other => other,
                    },
                    source: CheckSource::CheckRun,
                    url: opt_str(run, "html_url"),
                });
            }
            out.extend(jobs);
        }
        Ok(out)
    }

    /// Follow `next` links up to a bound, for lists that are needed whole.
    async fn all<T>(
        &self,
        first: String,
        items_key: Option<&str>,
        parse: fn(&Value) -> GitResult<T>,
    ) -> GitResult<Vec<T>> {
        let mut out = Vec::new();
        let mut url = Some(first);
        for _ in 0..MAX_INTERNAL_PAGES {
            let Some(u) = url.take() else { break };
            let resp = self.api.get(&u).await?;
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
}

// ---- JSON decoding helpers ----------------------------------------------------

fn missing(field: &str) -> GitError {
    GitError::Decode(format!("missing or invalid field `{field}`"))
}

fn array(v: &Value) -> GitResult<&Vec<Value>> {
    v.as_array()
        .ok_or_else(|| GitError::Decode("expected a JSON array".into()))
}

fn str_of(v: &Value, field: &str) -> GitResult<String> {
    v[field]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| missing(field))
}

fn opt_str(v: &Value, field: &str) -> Option<String> {
    v[field].as_str().map(str::to_string)
}

fn u64_of(v: &Value, field: &str) -> GitResult<u64> {
    v[field].as_u64().ok_or_else(|| missing(field))
}

fn flag(v: &Value, field: &str) -> bool {
    v[field].as_bool().unwrap_or(false)
}

fn opt_time(v: &Value, field: &str) -> GitResult<Option<DateTime<Utc>>> {
    match v[field].as_str() {
        None => Ok(None),
        Some(s) => DateTime::parse_from_rfc3339(s)
            .map(|d| Some(d.with_timezone(&Utc)))
            .map_err(|_| missing(field)),
    }
}

fn time_of(v: &Value, field: &str) -> GitResult<DateTime<Utc>> {
    opt_time(v, field)?.ok_or_else(|| missing(field))
}

/// Free text from the provider: empty when absent, always marked untrusted.
fn untrusted(v: &Value, field: &str) -> Untrusted<String> {
    Untrusted::new(v[field].as_str().unwrap_or_default().to_string())
}

fn names(v: &Value, key: &str) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x[key].as_str().or_else(|| x.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn to_page<T>(resp: &ApiResponse, parse: fn(&Value) -> GitResult<T>) -> GitResult<Page<T>> {
    let items = array(&resp.json)?
        .iter()
        .map(parse)
        .collect::<GitResult<Vec<T>>>()?;
    Ok(Page {
        items,
        next: resp.next.clone().map(PageCursor),
    })
}

fn parse_user(v: &Value) -> GitResult<ProviderUser> {
    Ok(ProviderUser {
        login: str_of(v, "login")?,
        id: u64_of(v, "id")?,
        name: opt_str(v, "name"),
    })
}

fn parse_repo(v: &Value) -> GitResult<Repository> {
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

fn parse_comment(v: &Value) -> GitResult<IssueComment> {
    Ok(IssueComment {
        id: u64_of(v, "id")?,
        author: opt_str(&v["user"], "login").unwrap_or_default(),
        body: untrusted(v, "body"),
        html_url: opt_str(v, "html_url").unwrap_or_default(),
        created_at: time_of(v, "created_at")?,
    })
}

fn parse_pull(v: &Value) -> GitResult<PullRequest> {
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

fn parse_review(v: &Value) -> GitResult<Review> {
    let state = match v["state"].as_str().unwrap_or_default() {
        "APPROVED" => ReviewState::Approved,
        "CHANGES_REQUESTED" => ReviewState::ChangesRequested,
        "DISMISSED" => ReviewState::Dismissed,
        "PENDING" => ReviewState::Pending,
        _ => ReviewState::Commented,
    };
    Ok(Review {
        reviewer: opt_str(&v["user"], "login").unwrap_or_default(),
        state,
        body: untrusted(v, "body"),
        commit_id: opt_str(v, "commit_id"),
        submitted_at: opt_time(v, "submitted_at")?,
    })
}

fn parse_status(v: &Value) -> GitResult<Check> {
    let state = match v["state"].as_str().unwrap_or_default() {
        "success" => CheckState::Success,
        "pending" => CheckState::Pending,
        _ => CheckState::Failure,
    };
    Ok(Check {
        name: str_of(v, "context")?,
        state,
        source: CheckSource::Status,
        url: opt_str(v, "target_url"),
    })
}

/// State of a check run, a workflow run or one of its jobs.
fn check_state(v: &Value) -> CheckState {
    if v["status"].as_str() != Some("completed") {
        CheckState::Pending
    } else {
        match v["conclusion"].as_str().unwrap_or_default() {
            "success" => CheckState::Success,
            "neutral" | "skipped" => CheckState::Neutral,
            // failure, timed_out, cancelled, action_required, stale, startup_failure, unknown
            _ => CheckState::Failure,
        }
    }
}

fn parse_check_run(v: &Value) -> GitResult<Check> {
    Ok(Check {
        name: str_of(v, "name")?,
        state: check_state(v),
        source: CheckSource::CheckRun,
        url: opt_str(v, "html_url"),
    })
}

fn parse_release(v: &Value) -> GitResult<Release> {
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

fn parse_run(v: &Value) -> GitResult<WorkflowRun> {
    Ok(WorkflowRun {
        id: u64_of(v, "id")?,
        name: opt_str(v, "name"),
        head_branch: opt_str(v, "head_branch"),
        head_sha: str_of(v, "head_sha")?,
        event: opt_str(v, "event").unwrap_or_default(),
        status: opt_str(v, "status"),
        conclusion: opt_str(v, "conclusion"),
        html_url: opt_str(v, "html_url").unwrap_or_default(),
        created_at: time_of(v, "created_at")?,
        updated_at: time_of(v, "updated_at")?,
    })
}

/// GitHub's documented wording for a right the token does not have.
pub fn lacks_right(message: &str) -> bool {
    message.contains("not accessible by personal access token")
}

/// `None` when the token has no right to read it.
fn readable<T>(result: GitResult<T>) -> GitResult<Option<T>> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(GitError::Forbidden(m)) if lacks_right(&m) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `Missing` only for GitHub's documented wording. Other refusals (an
/// archived repository, an organisation's sign-in rule) are passed on.
fn refused(e: GitError) -> GitResult<RightState> {
    match e {
        GitError::Forbidden(m) if lacks_right(&m) => Ok(RightState::Missing),
        e => Err(e),
    }
}

fn per_page(n: Option<u32>) -> Option<String> {
    Some(n.unwrap_or(50).clamp(1, 100).to_string())
}

#[async_trait]
impl GitProvider for GitHubProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::GitHub
    }

    async fn authenticated_user(&self) -> GitResult<ProviderUser> {
        parse_user(&self.api.get("/user").await?.json)
    }

    async fn list_repositories(&self, q: &RepoQuery) -> GitResult<Page<Repository>> {
        let first = match &q.org {
            Some(org) => format!(
                "/orgs/{}/repos{}",
                enc(org),
                query(&[
                    ("type", Some("all".into())),
                    ("sort", Some("updated".into())),
                    ("per_page", per_page(q.per_page))
                ])
            ),
            None => format!(
                "/user/repos{}",
                query(&[
                    ("visibility", Some("all".into())),
                    (
                        "affiliation",
                        Some("owner,collaborator,organization_member".into())
                    ),
                    ("sort", Some("updated".into())),
                    ("per_page", per_page(q.per_page)),
                ])
            ),
        };
        self.page(&Self::start(q.cursor.as_ref(), first), parse_repo)
            .await
    }

    async fn get_repository(&self, repo: &RepoRef) -> GitResult<Repository> {
        parse_repo(&self.api.get(&Self::repo_path(repo)).await?.json)
    }

    /// Reading rights are tried with a read. Writing rights are tried with an
    /// empty create request: it lacks every required field, so GitHub has
    /// nothing to act on. Without the right GitHub answers 403 "Resource not
    /// accessible by personal access token"; with it, 422 for the fields.
    async fn probe_right(&self, repo: &RepoRef, right: TokenRight) -> GitResult<RightState> {
        let base = Self::repo_path(repo);
        let path = match right {
            TokenRight::Statuses => {
                // A commit is needed: the newest one on the default branch.
                let branch = self.get_repository(repo).await?.default_branch;
                let url = format!("{base}/commits/{}/status?per_page=1", enc(&branch));
                return match self.api.get(&url).await {
                    Ok(_) => Ok(RightState::Granted),
                    Err(e) => refused(e),
                };
            }
            TokenRight::Contents => format!("{base}/git/refs"),
            TokenRight::PullRequests => format!("{base}/pulls"),
            TokenRight::Actions | TokenRight::Issues => {
                let list = match right {
                    TokenRight::Issues => "issues",
                    _ => "actions/runs",
                };
                return match self.api.get(&format!("{base}/{list}?per_page=1")).await {
                    Ok(_) => Ok(RightState::Granted),
                    Err(e) => refused(e),
                };
            }
        };
        match self.api.send(Method::POST, &path, &json!({})).await {
            Err(GitError::Validation(_)) => Ok(RightState::Granted),
            Err(e) => refused(e),
            // Not the answer to an empty request: conclude nothing.
            Ok(_) => Ok(RightState::Unknown),
        }
    }

    async fn list_issues(&self, repo: &RepoRef, q: &IssueQuery) -> GitResult<IssueList> {
        let first = format!(
            "{}/issues{}",
            Self::repo_path(repo),
            query(&[
                ("state", Some(q.state.as_str().into())),
                ("labels", (!q.labels.is_empty()).then(|| q.labels.join(","))),
                (
                    "since",
                    q.since
                        .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true))
                ),
                ("sort", Some("updated".into())),
                ("direction", Some("asc".into())),
                ("per_page", per_page(q.per_page)),
            ])
        );
        let url = Self::start(q.cursor.as_ref(), first);
        let resp = self
            .api
            .request(Method::GET, &url, None, q.if_none_match.as_deref())
            .await?;
        if resp.status == 304 {
            return Ok(IssueList {
                page: Page::empty(),
                etag: resp.etag.or_else(|| q.if_none_match.clone()),
                not_modified: true,
            });
        }
        let mut page = to_page(&resp, parse_issue)?;
        if !q.include_pull_requests {
            page.items.retain(|i| !i.is_pull_request);
        }
        Ok(IssueList {
            page,
            etag: resp.etag,
            not_modified: false,
        })
    }

    async fn get_issue(&self, repo: &RepoRef, number: u64) -> GitResult<Issue> {
        parse_issue(
            &self
                .api
                .get(&format!("{}/issues/{number}", Self::repo_path(repo)))
                .await?
                .json,
        )
    }

    async fn list_issue_comments(
        &self,
        repo: &RepoRef,
        number: u64,
        cursor: Option<&PageCursor>,
    ) -> GitResult<Page<IssueComment>> {
        let first = format!(
            "{}/issues/{number}/comments?per_page=100",
            Self::repo_path(repo)
        );
        self.page(&Self::start(cursor, first), parse_comment).await
    }

    async fn comment_on_issue(
        &self,
        repo: &RepoRef,
        number: u64,
        body: &str,
    ) -> GitResult<IssueComment> {
        let resp = self
            .api
            .send(
                Method::POST,
                &format!("{}/issues/{number}/comments", Self::repo_path(repo)),
                &json!({ "body": body }),
            )
            .await?;
        parse_comment(&resp.json)
    }

    async fn add_labels(
        &self,
        repo: &RepoRef,
        number: u64,
        labels: &[String],
    ) -> GitResult<Vec<String>> {
        let resp = self
            .api
            .send(
                Method::POST,
                &format!("{}/issues/{number}/labels", Self::repo_path(repo)),
                &json!({ "labels": labels }),
            )
            .await?;
        Ok(names(&resp.json, "name"))
    }

    async fn remove_label(&self, repo: &RepoRef, number: u64, label: &str) -> GitResult<()> {
        let path = format!(
            "{}/issues/{number}/labels/{}",
            Self::repo_path(repo),
            enc(label)
        );
        match self.api.request(Method::DELETE, &path, None, None).await {
            Ok(_) | Err(GitError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn assign(&self, repo: &RepoRef, number: u64, assignees: &[String]) -> GitResult<()> {
        self.api
            .send(
                Method::POST,
                &format!("{}/issues/{number}/assignees", Self::repo_path(repo)),
                &json!({ "assignees": assignees }),
            )
            .await?;
        Ok(())
    }

    async fn list_pull_requests(
        &self,
        repo: &RepoRef,
        q: &PullQuery,
    ) -> GitResult<Page<PullRequest>> {
        let first = format!(
            "{}/pulls{}",
            Self::repo_path(repo),
            query(&[
                ("state", Some(q.state.as_str().into())),
                // GitHub wants `owner:branch` for the head filter.
                (
                    "head",
                    q.head.as_ref().map(|h| if h.contains(':') {
                        h.clone()
                    } else {
                        format!("{}:{h}", repo.owner)
                    })
                ),
                ("base", q.base.clone()),
                ("per_page", per_page(q.per_page)),
            ])
        );
        self.page(&Self::start(q.cursor.as_ref(), first), parse_pull)
            .await
    }

    async fn get_pull_request(&self, repo: &RepoRef, number: u64) -> GitResult<PullRequest> {
        parse_pull(
            &self
                .api
                .get(&format!("{}/pulls/{number}", Self::repo_path(repo)))
                .await?
                .json,
        )
    }

    async fn update_pull_request_base(
        &self,
        repo: &RepoRef,
        number: u64,
        base: &str,
    ) -> GitResult<PullRequest> {
        crate::local::check_branch_name(base)?;
        let resp = self
            .api
            .send(
                Method::PATCH,
                &format!("{}/pulls/{number}", Self::repo_path(repo)),
                &json!({ "base": base }),
            )
            .await?;
        parse_pull(&resp.json)
    }

    async fn create_pull_request(
        &self,
        repo: &RepoRef,
        new: &NewPullRequest,
    ) -> GitResult<PullRequest> {
        let base = Self::repo_path(repo);
        let body = json!({ "title": new.title, "body": new.body, "head": new.head, "base": new.base, "draft": new.draft });
        let mut pr = parse_pull(
            &self
                .api
                .send(Method::POST, &format!("{base}/pulls"), &body)
                .await?
                .json,
        )?;
        if !new.labels.is_empty() {
            pr.labels = self.add_labels(repo, pr.number, &new.labels).await?;
        }
        if !new.reviewers.is_empty() {
            let resp = self
                .api
                .send(
                    Method::POST,
                    &format!("{base}/pulls/{}/requested_reviewers", pr.number),
                    &json!({ "reviewers": new.reviewers }),
                )
                .await?;
            pr.requested_reviewers = names(&resp.json["requested_reviewers"], "login");
        }
        Ok(pr)
    }

    async fn pull_request_checks(
        &self,
        repo: &RepoRef,
        head_sha: &str,
    ) -> GitResult<ChecksSummary> {
        let base = format!("{}/commits/{}", Self::repo_path(repo), enc(head_sha));
        let mut unread = Vec::new();
        // The combined-status endpoint already de-duplicates to the latest status per context.
        let statuses = self
            .all(
                format!("{base}/status?per_page=100"),
                Some("statuses"),
                parse_status,
            )
            .await;
        let mut checks = readable(statuses)?.unwrap_or_else(|| {
            unread.push(UnreadChecks::Statuses);
            Vec::new()
        });
        let runs = self
            .all(
                format!("{base}/check-runs?per_page=100&filter=latest"),
                Some("check_runs"),
                parse_check_run,
            )
            .await;
        match readable(runs)? {
            Some(runs) => checks.extend(runs),
            // GitHub has no Checks right for fine-grained tokens. Its own
            // Actions jobs are also readable with "Actions: read".
            None => match readable(self.actions_checks(repo, head_sha).await)? {
                Some(jobs) => {
                    checks.extend(jobs);
                    unread.push(UnreadChecks::OtherApps);
                }
                None => unread.push(UnreadChecks::CheckRuns),
            },
        }
        Ok(ChecksSummary {
            head_sha: head_sha.to_string(),
            checks,
            unread,
        })
    }

    async fn pull_request_reviews(&self, repo: &RepoRef, number: u64) -> GitResult<Vec<Review>> {
        self.all(
            format!(
                "{}/pulls/{number}/reviews?per_page=100",
                Self::repo_path(repo)
            ),
            None,
            parse_review,
        )
        .await
    }

    async fn merge_pull_request(
        &self,
        repo: &RepoRef,
        number: u64,
        request: &MergeRequest,
    ) -> GitResult<MergeResult> {
        let method = match request.strategy {
            MergeStrategy::Merge => "merge",
            MergeStrategy::Squash => "squash",
            MergeStrategy::Rebase => "rebase",
        };
        let mut body = json!({ "merge_method": method });
        if let Some(sha) = &request.expected_head_sha {
            body["sha"] = json!(sha);
        }
        if let Some(t) = &request.commit_title {
            body["commit_title"] = json!(t);
        }
        if let Some(m) = &request.commit_message {
            body["commit_message"] = json!(m);
        }
        let resp = self
            .api
            .send(
                Method::PUT,
                &format!("{}/pulls/{number}/merge", Self::repo_path(repo)),
                &body,
            )
            .await?;
        Ok(MergeResult {
            merged: flag(&resp.json, "merged"),
            sha: opt_str(&resp.json, "sha"),
            message: opt_str(&resp.json, "message").unwrap_or_default(),
        })
    }

    async fn branch_protection(&self, repo: &RepoRef, branch: &str) -> GitResult<BranchProtection> {
        let branch_path = format!("{}/branches/{}", Self::repo_path(repo), enc(branch));
        // Readable with ordinary access: whether the branch is protected and its required contexts.
        let summary = self.api.get(&branch_path).await?.json;
        let mut out = BranchProtection {
            protected: flag(&summary, "protected"),
            required_checks: names(
                &summary["protection"]["required_status_checks"]["contexts"],
                "",
            ),
            ..BranchProtection::default()
        };
        if !out.protected {
            out.details_available = true;
            return Ok(out);
        }
        // The full rule set needs admin rights. Without them the caller is told
        // the details are unknown rather than being handed permissive defaults.
        let detail = match self.api.get(&format!("{branch_path}/protection")).await {
            Ok(r) => r.json,
            Err(GitError::Forbidden(_) | GitError::NotFound { .. }) => return Ok(out),
            Err(e) => return Err(e),
        };
        out.details_available = true;
        let checks = &detail["required_status_checks"];
        let mut required = names(&checks["contexts"], "");
        for c in names(&checks["checks"], "context") {
            if !required.contains(&c) {
                required.push(c);
            }
        }
        if !required.is_empty() {
            out.required_checks = required;
        }
        out.strict_checks = flag(checks, "strict");
        let reviews = &detail["required_pull_request_reviews"];
        out.required_approving_reviews = reviews["required_approving_review_count"]
            .as_u64()
            .unwrap_or(0) as u32;
        out.require_code_owner_reviews = flag(reviews, "require_code_owner_reviews");
        out.enforce_admins = flag(&detail["enforce_admins"], "enabled");
        out.required_linear_history = flag(&detail["required_linear_history"], "enabled");
        out.allow_force_pushes = flag(&detail["allow_force_pushes"], "enabled");
        Ok(out)
    }

    async fn list_releases(
        &self,
        repo: &RepoRef,
        cursor: Option<&PageCursor>,
    ) -> GitResult<Page<Release>> {
        let first = format!("{}/releases?per_page=50", Self::repo_path(repo));
        self.page(&Self::start(cursor, first), parse_release).await
    }

    async fn create_release(&self, repo: &RepoRef, new: &NewRelease) -> GitResult<Release> {
        let mut body = json!({
            "tag_name": new.tag_name, "body": new.body, "draft": new.draft,
            "prerelease": new.prerelease, "generate_release_notes": new.generate_notes,
        });
        if let Some(t) = &new.target_commitish {
            body["target_commitish"] = json!(t);
        }
        if let Some(n) = &new.name {
            body["name"] = json!(n);
        }
        parse_release(
            &self
                .api
                .send(
                    Method::POST,
                    &format!("{}/releases", Self::repo_path(repo)),
                    &body,
                )
                .await?
                .json,
        )
    }

    async fn list_workflow_runs(
        &self,
        repo: &RepoRef,
        q: &WorkflowRunQuery,
    ) -> GitResult<Page<WorkflowRun>> {
        let first = format!(
            "{}/actions/runs{}",
            Self::repo_path(repo),
            query(&[
                ("branch", q.branch.clone()),
                ("head_sha", q.head_sha.clone()),
                ("event", q.event.clone()),
                ("status", q.status.clone()),
                ("per_page", per_page(q.per_page))
            ])
        );
        let resp = self.api.get(&Self::start(q.cursor.as_ref(), first)).await?;
        let items = array(&resp.json["workflow_runs"])?
            .iter()
            .map(parse_run)
            .collect::<GitResult<Vec<_>>>()?;
        Ok(Page {
            items,
            next: resp.next.map(PageCursor),
        })
    }
}
