//! Forgejo REST API implementation of [`GitProvider`].
//!
//! Works with any Forgejo instance (codeberg.org or self-hosted) by its
//! address. Every endpoint, field and header used here was checked against
//! Forgejo's documentation and the API reference each instance publishes:
//!
//! * API usage, authentication, pagination:
//!   <https://forgejo.org/docs/latest/user/api-usage/>
//! * Token scopes: <https://forgejo.org/docs/latest/user/token-scope/>
//! * Reference: `<instance>/api/swagger` (`<instance>/swagger.v1.json`),
//!   read on codeberg.org (Forgejo 17) on 2026-12-22.
//!
//! Authentication: a personal access token sent as `Authorization: token …`
//! (API usage, "More on the Authorization: header"). Lists are paged with
//! `page` and `limit`; the next page comes from the `Link` header.
//!
//! What Forgejo does differently from GitHub, and how it is handled:
//! * Test results: Forgejo Actions and other services report commit
//!   statuses. There are no check runs, so nothing is "unread".
//! * Drafts: Forgejo marks a pull request as work in progress by a `WIP:`
//!   title prefix (its default `WORK_IN_PROGRESS_PREFIXES`), not by a field.
//! * Labels on a new pull request are added afterwards by name, because the
//!   create request only takes label ids.
//! * Release notes cannot be written by the server: asking for them is
//!   refused as unsupported rather than silently ignored.
//!
//! Gitea shares much of this API but differs in the merge request body, the
//! workflow-run list and the label-removal path, so it is not served here.

use super::GitProvider;
use super::http::{ApiClient, enc, query};
use super::json::*;
use super::types::*;
use crate::error::{GitError, GitResult};
use crate::service::{RightState, TokenRight};
use async_trait::async_trait;
use chrono::SecondsFormat;
use reqwest::Method;
use serde_json::{Value, json};

/// The token scopes the wired features need (token-scope docs): the account
/// name (`read:user`), code, pull requests, statuses and Actions runs
/// (`write:repository`), and labels and comments, which Forgejo serves under
/// its issue routes also for pull requests (`write:issue`).
pub const NEEDED_SCOPES: [&str; 3] = ["write:repository", "write:issue", "read:user"];

/// Where the API lives under an instance's address.
const API_PATH: &str = "/api/v1";
/// Forgejo's default `[api] MAX_RESPONSE_ITEMS` (API usage, "Pagination").
const MAX_LIMIT: u32 = 50;
/// The title prefix Forgejo reads as "work in progress" by default.
const WIP_PREFIX: &str = "WIP: ";

/// The API base (`https://host[/path]/api/v1`) for an instance address as a
/// person types it (`codeberg.org`, `https://git.example.com/`, or the API
/// address itself).
///
/// Like a GitHub Enterprise address, it must be https; plain http is
/// accepted only for this computer (`localhost`, `127.0.0.1`, `::1`), for a
/// local instance. No user name, password, query or fragment: the token is
/// the only credential and goes only to this address.
pub fn forgejo_api_base(address: &str) -> GitResult<String> {
    let typed = address.trim();
    if typed.is_empty() {
        return Err(GitError::invalid("enter the address of the Forgejo server"));
    }
    let with_scheme = if typed.contains("://") {
        typed.to_string()
    } else {
        format!("https://{typed}")
    };
    let url = reqwest::Url::parse(&with_scheme)
        .map_err(|_| GitError::invalid(format!("{typed:?} is not a web address")))?;
    let host = url
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| GitError::invalid(format!("{typed:?} has no server name")))?;
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1");
    match url.scheme() {
        "https" => {}
        "http" if local => {}
        _ => {
            return Err(GitError::invalid(
                "the address must start with https:// (http:// only for a server on this computer)",
            ));
        }
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(GitError::invalid(
            "the address must not contain a user name or password",
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(GitError::invalid(
            "the address must not contain ? or # parts",
        ));
    }
    let path = url.path().trim_end_matches('/');
    let path = path.strip_suffix(API_PATH).unwrap_or(path);
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    Ok(format!("{}://{host}{port}{path}{API_PATH}", url.scheme()))
}

/// The instance's web address (`https://host[/path]/`) for an API base made
/// by [`forgejo_api_base`]: where its pages are and where git talks to.
pub fn forgejo_web_root(api_base: &str) -> String {
    let base = api_base.trim_end_matches('/');
    format!("{}/", base.strip_suffix(API_PATH).unwrap_or(base))
}

/// Forgejo's wording when a token lacks a scope (403, from its
/// `tokenRequiresScopes` check): "token does not have at least one of
/// required scope(s): [write:repository]".
pub fn lacks_scope(message: &str) -> bool {
    message.contains("token does not have at least one of required scope")
}

fn refused(e: GitError) -> GitResult<RightState> {
    match e {
        GitError::Forbidden(m) if lacks_scope(&m) => Ok(RightState::Missing),
        e => Err(e),
    }
}

fn limit(n: Option<u32>) -> Option<String> {
    Some(n.unwrap_or(MAX_LIMIT).clamp(1, MAX_LIMIT).to_string())
}

/// `CommitStatusState`: pending, success, error, failure, warning, skipped.
fn status_state(state: &str) -> CheckState {
    match state {
        "success" => CheckState::Success,
        "pending" => CheckState::Pending,
        // Finished without a verdict: does not block, is not a pass.
        "warning" | "skipped" => CheckState::Neutral,
        // error, failure, and anything this build does not know.
        _ => CheckState::Failure,
    }
}

fn parse_status(v: &Value) -> GitResult<Check> {
    Ok(Check {
        name: str_of(v, "context")?,
        state: status_state(v["status"].as_str().unwrap_or_default()),
        source: CheckSource::Status,
        url: opt_str(v, "target_url").filter(|u| !u.is_empty()),
    })
}

/// `PullReview`; `None` for a review request, which is not a review.
fn parse_review(v: &Value) -> GitResult<Option<Review>> {
    let state = match v["state"].as_str().unwrap_or_default() {
        _ if flag(v, "dismissed") => ReviewState::Dismissed,
        "APPROVED" => ReviewState::Approved,
        "REQUEST_CHANGES" => ReviewState::ChangesRequested,
        "PENDING" => ReviewState::Pending,
        "REQUEST_REVIEW" => return Ok(None),
        _ => ReviewState::Commented,
    };
    Ok(Some(Review {
        reviewer: opt_str(&v["user"], "login").unwrap_or_default(),
        state,
        body: untrusted(v, "body"),
        commit_id: opt_str(v, "commit_id"),
        submitted_at: opt_time(v, "submitted_at")?,
    }))
}

/// `ActionRun`. Forgejo has one status word; a finished one is also the conclusion.
fn parse_run(v: &Value) -> GitResult<WorkflowRun> {
    let status = opt_str(v, "status");
    let finished = matches!(
        status.as_deref(),
        Some("success" | "failure" | "cancelled" | "skipped")
    );
    Ok(WorkflowRun {
        id: u64_of(v, "id")?,
        name: opt_str(v, "title").or_else(|| opt_str(v, "workflow_id")),
        head_branch: opt_str(v, "prettyref"),
        head_sha: str_of(v, "commit_sha")?,
        event: opt_str(v, "event").unwrap_or_default(),
        conclusion: status.clone().filter(|_| finished),
        status,
        html_url: opt_str(v, "html_url").unwrap_or_default(),
        created_at: time_of(v, "created")?,
        updated_at: time_of(v, "updated")?,
    })
}

pub struct ForgejoProvider {
    api: ApiClient,
}

impl ForgejoProvider {
    /// `api_base`: from [`forgejo_api_base`], e.g. `https://codeberg.org/api/v1`.
    pub fn new(api_base: &str, token: &str) -> GitResult<Self> {
        Self::with_client(super::http::client()?, api_base, token)
    }

    pub(crate) fn with_client(
        http: reqwest::Client,
        api_base: &str,
        token: &str,
    ) -> GitResult<Self> {
        if token.trim().is_empty() {
            return Err(GitError::MissingCredential("empty access token".into()));
        }
        let api = ApiClient::new(
            http,
            api_base,
            &format!("token {}", token.trim()),
            &[("accept", "application/json")],
        )?;
        Ok(Self { api })
    }

    async fn page<T>(&self, url: &str, parse: fn(&Value) -> GitResult<T>) -> GitResult<Page<T>> {
        to_page(&self.api.get(url).await?, parse)
    }

    /// Probe a write right with an empty create request: without the scope
    /// Forgejo refuses before reading the body (403); with it, the body
    /// fails validation (422) and nothing is created.
    async fn probe_write(&self, path: &str) -> GitResult<RightState> {
        match self.api.send(Method::POST, path, &json!({})).await {
            Err(GitError::Validation(_)) => Ok(RightState::Granted),
            Err(e) => refused(e),
            Ok(_) => Ok(RightState::Unknown),
        }
    }

    async fn probe_read(&self, path: &str) -> GitResult<RightState> {
        match self.api.get(path).await {
            Ok(_) => Ok(RightState::Granted),
            Err(e) => refused(e),
        }
    }
}

#[async_trait]
impl GitProvider for ForgejoProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Forgejo
    }

    /// `GET /user` (needs `read:user`).
    async fn authenticated_user(&self) -> GitResult<ProviderUser> {
        parse_user(&self.api.get("/user").await?.json)
    }

    /// `GET /user/repos`: the account's own repositories and those it reaches
    /// as a collaborator or through an organisation team. `GET /orgs/{org}/repos`
    /// for one organisation.
    async fn list_repositories(&self, q: &RepoQuery) -> GitResult<Page<Repository>> {
        let first = match &q.org {
            Some(org) => format!(
                "/orgs/{}/repos{}",
                enc(org),
                query(&[("limit", limit(q.per_page))])
            ),
            None => format!(
                "/user/repos{}",
                query(&[
                    ("order_by", Some("recentupdate".into())),
                    ("limit", limit(q.per_page)),
                ])
            ),
        };
        self.page(&start(q.cursor.as_ref(), first), parse_repo)
            .await
    }

    async fn get_repository(&self, repo: &RepoRef) -> GitResult<Repository> {
        parse_repo(&self.api.get(&repo_path(repo)).await?.json)
    }

    /// Scopes are per area, not per repository, and Forgejo names a missing
    /// one in its refusal (see [`lacks_scope`]). Code and pull requests share
    /// `write:repository`; labels and comments need `write:issue`.
    async fn probe_right(&self, repo: &RepoRef, right: TokenRight) -> GitResult<RightState> {
        let base = repo_path(repo);
        match right {
            TokenRight::Contents | TokenRight::PullRequests => {
                self.probe_write(&format!("{base}/pulls")).await
            }
            TokenRight::Issues => self.probe_write(&format!("{base}/issues")).await,
            // A server without Actions (an older Forgejo, or Actions turned
            // off) has no such route and answers 404: the right cannot be
            // established there, which is not a failure of the check.
            TokenRight::Actions => match self
                .probe_read(&format!("{base}/actions/runs?limit=1"))
                .await
            {
                Err(GitError::NotFound { .. }) => Ok(RightState::Unknown),
                other => other,
            },
            TokenRight::Statuses => {
                let branch = self.get_repository(repo).await?.default_branch;
                self.probe_read(&format!("{base}/commits/{}/status?limit=1", enc(&branch)))
                    .await
            }
        }
    }

    /// `GET /repos/{owner}/{repo}/issues`, least recently updated first.
    /// Forgejo matches any of the given labels; all are required here, so
    /// the rest are filtered out after reading.
    async fn list_issues(&self, repo: &RepoRef, q: &IssueQuery) -> GitResult<IssueList> {
        let first = format!(
            "{}/issues{}",
            repo_path(repo),
            query(&[
                ("state", Some(q.state.as_str().into())),
                ("type", (!q.include_pull_requests).then(|| "issues".into())),
                ("labels", (!q.labels.is_empty()).then(|| q.labels.join(","))),
                (
                    "since",
                    q.since
                        .map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true))
                ),
                ("sort", Some("leastupdate".into())),
                ("limit", limit(q.per_page)),
            ])
        );
        let url = start(q.cursor.as_ref(), first);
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
        page.items.retain(|i| {
            (q.include_pull_requests || !i.is_pull_request)
                && q.labels.iter().all(|l| i.labels.contains(l))
        });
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
                .get(&format!("{}/issues/{number}", repo_path(repo)))
                .await?
                .json,
        )
    }

    /// `GET …/issues/{index}/comments` returns every comment at once.
    async fn list_issue_comments(
        &self,
        repo: &RepoRef,
        number: u64,
        cursor: Option<&PageCursor>,
    ) -> GitResult<Page<IssueComment>> {
        let first = format!("{}/issues/{number}/comments", repo_path(repo));
        self.page(&start(cursor, first), parse_comment).await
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
                &format!("{}/issues/{number}/comments", repo_path(repo)),
                &json!({ "body": body }),
            )
            .await?;
        parse_comment(&resp.json)
    }

    /// `POST …/issues/{index}/labels` takes label names (`IssueLabelsOption`).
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
                &format!("{}/issues/{number}/labels", repo_path(repo)),
                &json!({ "labels": labels }),
            )
            .await?;
        Ok(names(&resp.json, "name"))
    }

    /// `DELETE …/issues/{index}/labels/{identifier}`, name or id.
    async fn remove_label(&self, repo: &RepoRef, number: u64, label: &str) -> GitResult<()> {
        let path = format!("{}/issues/{number}/labels/{}", repo_path(repo), enc(label));
        match self.api.request(Method::DELETE, &path, None, None).await {
            Ok(_) | Err(GitError::NotFound { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Forgejo sets the whole assignee list (`PATCH …/issues/{index}`), so
    /// the ones already there are kept.
    async fn assign(&self, repo: &RepoRef, number: u64, assignees: &[String]) -> GitResult<()> {
        let mut all = self.get_issue(repo, number).await?.assignees;
        for a in assignees {
            if !all.iter().any(|x| x.eq_ignore_ascii_case(a)) {
                all.push(a.clone());
            }
        }
        self.api
            .send(
                Method::PATCH,
                &format!("{}/issues/{number}", repo_path(repo)),
                &json!({ "assignees": all }),
            )
            .await?;
        Ok(())
    }

    /// `GET …/pulls` (`repoListPullRequests`) with `state`, `sort` and
    /// `limit`, and `page` through the `Link` header. The operation has no
    /// branch filter, so head and base are matched after reading.
    /// A lookup by head branch reads every page (up to the internal bound of
    /// pages, the most recently updated first) and returns the matches as one
    /// page: the pull request may be on any page, not only the first.
    async fn list_pull_requests(
        &self,
        repo: &RepoRef,
        q: &PullQuery,
    ) -> GitResult<Page<PullRequest>> {
        let head = q
            .head
            .as_ref()
            .map(|h| h.split_once(':').map_or(h.as_str(), |(_, b)| b).to_string());
        let keep = |p: &PullRequest| {
            head.as_ref().is_none_or(|h| &p.head_ref == h)
                && q.base.as_ref().is_none_or(|b| &p.base_ref == b)
        };
        let url = |per_page| {
            format!(
                "{}/pulls{}",
                repo_path(repo),
                query(&[
                    ("state", Some(q.state.as_str().into())),
                    ("sort", Some("recentupdate".into())),
                    ("limit", limit(per_page)),
                ])
            )
        };
        if head.is_some() && q.cursor.is_none() {
            let mut items = all_pages(&self.api, url(None), None, parse_pull).await?;
            items.retain(keep);
            return Ok(Page { items, next: None });
        }
        let mut page = self
            .page(&start(q.cursor.as_ref(), url(q.per_page)), parse_pull)
            .await?;
        page.items.retain(keep);
        Ok(page)
    }

    async fn get_pull_request(&self, repo: &RepoRef, number: u64) -> GitResult<PullRequest> {
        parse_pull(
            &self
                .api
                .get(&format!("{}/pulls/{number}", repo_path(repo)))
                .await?
                .json,
        )
    }

    /// `POST …/pulls`, then labels by name and `POST …/requested_reviewers`.
    async fn create_pull_request(
        &self,
        repo: &RepoRef,
        new: &NewPullRequest,
    ) -> GitResult<PullRequest> {
        let base = repo_path(repo);
        let title = if new.draft {
            format!("{WIP_PREFIX}{}", new.title)
        } else {
            new.title.clone()
        };
        let body = json!({ "title": title, "body": new.body, "head": new.head, "base": new.base });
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
            // The answer is the list of review requests, each with its reviewer.
            let requested: Vec<String> = array(&resp.json)?
                .iter()
                .filter_map(|r| opt_str(&r["user"], "login"))
                .collect();
            for login in requested {
                if !pr.requested_reviewers.contains(&login) {
                    pr.requested_reviewers.push(login);
                }
            }
        }
        Ok(pr)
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
                &format!("{}/pulls/{number}", repo_path(repo)),
                &json!({ "base": base }),
            )
            .await?;
        parse_pull(&resp.json)
    }

    /// `GET …/commits/{ref}/status`: the newest status of every context.
    async fn pull_request_checks(
        &self,
        repo: &RepoRef,
        head_sha: &str,
    ) -> GitResult<ChecksSummary> {
        let checks = all_pages(
            &self.api,
            format!(
                "{}/commits/{}/status?limit={MAX_LIMIT}",
                repo_path(repo),
                enc(head_sha)
            ),
            Some("statuses"),
            parse_status,
        )
        .await?;
        Ok(ChecksSummary {
            head_sha: head_sha.to_string(),
            checks,
            unread: Vec::new(),
        })
    }

    async fn pull_request_reviews(&self, repo: &RepoRef, number: u64) -> GitResult<Vec<Review>> {
        let all = all_pages(
            &self.api,
            format!(
                "{}/pulls/{number}/reviews?limit={MAX_LIMIT}",
                repo_path(repo)
            ),
            None,
            parse_review,
        )
        .await?;
        Ok(all.into_iter().flatten().collect())
    }

    /// `POST …/pulls/{index}/merge` (`MergePullRequestOption`). Forgejo
    /// answers without the merge commit, so the pull request is read again.
    async fn merge_pull_request(
        &self,
        repo: &RepoRef,
        number: u64,
        request: &MergeRequest,
    ) -> GitResult<MergeResult> {
        let style = match request.strategy {
            MergeStrategy::Merge => "merge",
            MergeStrategy::Squash => "squash",
            MergeStrategy::Rebase => "rebase",
        };
        let mut body = json!({ "Do": style });
        if let Some(sha) = &request.expected_head_sha {
            body["head_commit_id"] = json!(sha);
        }
        if let Some(t) = &request.commit_title {
            body["MergeTitleField"] = json!(t);
        }
        if let Some(m) = &request.commit_message {
            body["MergeMessageField"] = json!(m);
        }
        self.api
            .send(
                Method::POST,
                &format!("{}/pulls/{number}/merge", repo_path(repo)),
                &body,
            )
            .await?;
        let after = self.get_pull_request(repo, number).await?;
        Ok(MergeResult {
            merged: after.state == PullState::Merged,
            sha: after.merge_commit_sha,
            message: String::new(),
        })
    }

    /// `GET …/branches/{branch}` tells anyone who may read the repository
    /// whether the branch is protected, its required statuses and approvals.
    /// The rest of the rule (`GET …/branch_protections/{name}`) needs
    /// repository admin; without it the details are reported unknown.
    async fn branch_protection(&self, repo: &RepoRef, branch: &str) -> GitResult<BranchProtection> {
        let base = repo_path(repo);
        let summary = self
            .api
            .get(&format!("{base}/branches/{}", enc(branch)))
            .await?
            .json;
        let mut out = BranchProtection {
            protected: flag(&summary, "protected"),
            ..BranchProtection::default()
        };
        if flag(&summary, "enable_status_check") {
            out.required_checks = names(&summary["status_check_contexts"], "");
        }
        out.required_approving_reviews = summary["required_approvals"].as_u64().unwrap_or(0) as u32;
        let rule = opt_str(&summary, "effective_branch_protection_name").filter(|r| !r.is_empty());
        let Some(rule) = rule.filter(|_| out.protected) else {
            out.details_available = !out.protected;
            return Ok(out);
        };
        let detail = match self
            .api
            .get(&format!("{base}/branch_protections/{}", enc(&rule)))
            .await
        {
            Ok(r) => r.json,
            Err(GitError::Forbidden(_) | GitError::NotFound { .. }) => return Ok(out),
            Err(e) => return Err(e),
        };
        out.details_available = true;
        out.strict_checks = flag(&detail, "block_on_outdated_branch");
        out.enforce_admins = flag(&detail, "apply_to_admins");
        Ok(out)
    }

    async fn list_releases(
        &self,
        repo: &RepoRef,
        cursor: Option<&PageCursor>,
    ) -> GitResult<Page<Release>> {
        let first = format!("{}/releases?limit={MAX_LIMIT}", repo_path(repo));
        self.page(&start(cursor, first), parse_release).await
    }

    async fn create_release(&self, repo: &RepoRef, new: &NewRelease) -> GitResult<Release> {
        if new.generate_notes {
            return Err(GitError::Unsupported(
                "Forgejo cannot write release notes by itself; write them into the release text"
                    .into(),
            ));
        }
        let mut body = json!({
            "tag_name": new.tag_name, "body": new.body, "draft": new.draft,
            "prerelease": new.prerelease,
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
                    &format!("{}/releases", repo_path(repo)),
                    &body,
                )
                .await?
                .json,
        )
    }

    /// `GET …/actions/runs` (Forgejo Actions). `branch` becomes the `ref`
    /// filter (`refs/heads/<branch>`); `status` takes Forgejo's words
    /// (`waiting`, `running`, `success`, `failure`, …).
    async fn list_workflow_runs(
        &self,
        repo: &RepoRef,
        q: &WorkflowRunQuery,
    ) -> GitResult<Page<WorkflowRun>> {
        let first = format!(
            "{}/actions/runs{}",
            repo_path(repo),
            query(&[
                ("ref", q.branch.as_ref().map(|b| format!("refs/heads/{b}"))),
                ("head_sha", q.head_sha.clone()),
                ("event", q.event.clone()),
                ("status", q.status.clone()),
                ("limit", limit(q.per_page)),
            ])
        );
        let resp = self.api.get(&start(q.cursor.as_ref(), first)).await?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_addresses_become_api_bases() {
        for (typed, base) in [
            ("codeberg.org", "https://codeberg.org/api/v1"),
            ("https://codeberg.org/", "https://codeberg.org/api/v1"),
            (
                "https://codeberg.org/api/v1/",
                "https://codeberg.org/api/v1",
            ),
            (
                "https://git.example.com:3000/forgejo",
                "https://git.example.com:3000/forgejo/api/v1",
            ),
            ("http://localhost:3000", "http://localhost:3000/api/v1"),
            ("http://127.0.0.1:3000/", "http://127.0.0.1:3000/api/v1"),
            ("http://[::1]:3000", "http://[::1]:3000/api/v1"),
        ] {
            assert_eq!(forgejo_api_base(typed).unwrap(), base, "{typed}");
        }
        for bad in [
            "",
            "http://codeberg.org",
            "ftp://codeberg.org",
            "https://me:pw@codeberg.org",
            "https://codeberg.org/?next=evil",
            "https://codeberg.org/#x",
            "https://",
            "not an address at all",
        ] {
            assert!(forgejo_api_base(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn web_root_is_the_instance() {
        assert_eq!(
            forgejo_web_root("https://codeberg.org/api/v1"),
            "https://codeberg.org/"
        );
        assert_eq!(
            forgejo_web_root("https://git.example.com/forgejo/api/v1"),
            "https://git.example.com/forgejo/"
        );
    }

    #[test]
    fn status_words_and_scope_refusals() {
        assert_eq!(status_state("success"), CheckState::Success);
        assert_eq!(status_state("pending"), CheckState::Pending);
        assert_eq!(status_state("warning"), CheckState::Neutral);
        assert_eq!(status_state("skipped"), CheckState::Neutral);
        assert_eq!(status_state("error"), CheckState::Failure);
        assert_eq!(status_state("failure"), CheckState::Failure);
        assert!(lacks_scope(
            "token does not have at least one of required scope(s): [write:issue]"
        ));
        assert!(!lacks_scope(
            "user should have a permission to write to this branch"
        ));
    }
}
