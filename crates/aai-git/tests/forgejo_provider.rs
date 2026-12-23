//! Forgejo provider contract tests against a loopback server that answers
//! with the JSON shapes of Forgejo's API reference (`swagger.v1.json`:
//! `User`, `Repository`, `Issue`, `PullRequest`, `CombinedStatus`,
//! `PullReview`, `Branch`, `BranchProtection`, `ActionRun`). No real Forgejo
//! instance is contacted and the token is made up.

use aai_git::provider::*;
use aai_git::service::{RightState, TokenRight};
use aai_git::{ForgejoProvider, GitError};
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const TOKEN: &str = "0123456789abcdef0123456789abcdef01234567";
const T: &str = "2026-06-01T10:00:00Z";

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    query: String,
    authorization: String,
    body: Value,
}

#[derive(Default)]
struct World {
    base: String,
    seen: Vec<Seen>,
    /// Scopes the token lacks, by area (`repository`, `issue`).
    lacks: Vec<&'static str>,
    /// Answer of the next merge request.
    merge_refused: bool,
    merged: bool,
    protection_readable: bool,
    /// The pull request list spans two pages; `aai/fix` is on the second.
    pulls_paged: bool,
    /// A server without Actions: `/actions/runs` is not a route.
    no_actions: bool,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Fake {
    fn base(&self) -> String {
        self.0.lock().unwrap().base.clone()
    }
    fn last(&self, path_suffix: &str) -> Seen {
        self.0
            .lock()
            .unwrap()
            .seen
            .iter()
            .rev()
            .find(|s| s.path.ends_with(path_suffix))
            .cloned()
            .expect("no such request")
    }
    fn writes(&self, method: &str, path_suffix: &str) -> Vec<Value> {
        self.0
            .lock()
            .unwrap()
            .seen
            .iter()
            .filter(|s| s.method == method && s.path.ends_with(path_suffix))
            .map(|s| s.body.clone())
            .collect()
    }
}

fn user(login: &str, id: u64) -> Value {
    json!({"id": id, "login": login, "login_name": "", "full_name": "Ada Forge", "email": "",
           "avatar_url": "", "html_url": format!("https://forge.test/{login}"), "is_admin": false})
}

fn repo(owner: &str, name: &str, private: bool, push: bool) -> Value {
    json!({"id": 7, "owner": user(owner, 3), "name": name, "full_name": format!("{owner}/{name}"),
           "description": "a repo", "private": private, "fork": false, "archived": false,
           "html_url": format!("https://forge.test/{owner}/{name}"),
           "clone_url": format!("https://forge.test/{owner}/{name}.git"),
           "default_branch": "main", "permissions": {"admin": false, "push": push, "pull": true}})
}

fn issue(number: u64, labels: &[&str], pull: bool) -> Value {
    json!({"id": number + 100, "number": number, "title": format!("issue {number}"), "body": "text",
           "user": user("bob", 9), "state": "open", "comments": 1,
           "labels": labels.iter().map(|l| json!({"id": 1, "name": l, "color": "ff0000"})).collect::<Vec<_>>(),
           "assignees": [user("carol", 10)], "html_url": format!("https://forge.test/acme/widgets/issues/{number}"),
           "created_at": T, "updated_at": T, "closed_at": null,
           "pull_request": if pull { json!({"merged": false, "merged_at": null}) } else { Value::Null }})
}

fn pull(number: u64, head: &str, merged: bool) -> Value {
    json!({"id": number + 500, "number": number, "title": "WIP: work", "body": "", "user": user("ada", 3),
           "state": if merged { "closed" } else { "open" }, "draft": !merged, "mergeable": true,
           "merged": merged, "merged_at": if merged { json!(T) } else { Value::Null },
           "merge_commit_sha": if merged { json!("m3rg3d") } else { Value::Null },
           "head": {"label": head, "ref": head, "sha": "abc123", "repo_id": 7},
           "base": {"label": "main", "ref": "main", "sha": "def456", "repo_id": 7},
           "labels": [], "requested_reviewers": [], "html_url": format!("https://forge.test/acme/widgets/pulls/{number}"),
           "created_at": T, "updated_at": T})
}

fn scope_refusal(area: &str, write: bool) -> (StatusCode, Value) {
    let level = if write { "write" } else { "read" };
    (
        StatusCode::FORBIDDEN,
        json!({"message": format!("token does not have at least one of required scope(s): [{level}:{area}]"), "url": "https://forge.test/api/swagger"}),
    )
}

fn answer(
    world: &mut World,
    method: &Method,
    path: &str,
    query: &str,
) -> (StatusCode, Value, Option<String>) {
    let ok = StatusCode::OK;
    let p = path.strip_prefix("/api/v1").unwrap_or(path);
    let write = *method != Method::GET;
    let area = if p.contains("/issues") {
        "issue"
    } else {
        "repository"
    };
    if p.starts_with("/repos/") && world.lacks.contains(&area) {
        let (s, b) = scope_refusal(area, write);
        return (s, b, None);
    }
    let base = world.base.clone();
    match (method.as_str(), p) {
        ("GET", "/user") => (ok, user("ada", 3), None),
        ("GET", "/user/repos") if !query.contains("page=2") => (
            ok,
            json!([
                repo("ada", "personal", false, true),
                repo("acme", "widgets", true, true)
            ]),
            Some(format!(
                "<{base}/api/v1/user/repos?limit=2&page=2>; rel=\"next\", <{base}/api/v1/user/repos?limit=2&page=2>; rel=\"last\""
            )),
        ),
        ("GET", "/user/repos") => (ok, json!([repo("acme", "site", false, false)]), None),
        ("GET", "/orgs/acme/repos") => (ok, json!([repo("acme", "widgets", true, true)]), None),
        ("GET", "/repos/acme/widgets") => (ok, repo("acme", "widgets", true, true), None),
        ("GET", "/repos/acme/widgets/issues") => (
            ok,
            json!([
                issue(1, &["bug", "aai"], false),
                issue(2, &["bug"], false),
                issue(3, &["bug", "aai"], true)
            ]),
            None,
        ),
        ("GET", "/repos/acme/widgets/issues/5") => (ok, issue(5, &[], false), None),
        ("PATCH", "/repos/acme/widgets/issues/5") => {
            (StatusCode::CREATED, issue(5, &[], false), None)
        }
        ("POST", "/repos/acme/widgets/issues") | ("POST", "/repos/acme/widgets/pulls")
            if query.is_empty() && world.seen.last().is_some_and(|s| s.body == json!({})) =>
        {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                json!([{"fieldNames": ["Title"], "classification": "RequiredError", "message": "Required"}]),
                None,
            )
        }
        ("POST", "/repos/acme/widgets/pulls") => {
            (StatusCode::CREATED, pull(12, "aai/fix", false), None)
        }
        ("GET", "/repos/acme/widgets/pulls") if world.pulls_paged && !query.contains("page=2") => (
            ok,
            json!([pull(13, "other", false), pull(11, "older", false)]),
            Some(format!(
                "<{base}/api/v1/repos/acme/widgets/pulls?limit=50&page=2&sort=recentupdate&state=open>; rel=\"next\", <{base}/api/v1/repos/acme/widgets/pulls?limit=50&page=2&sort=recentupdate&state=open>; rel=\"last\""
            )),
        ),
        ("GET", "/repos/acme/widgets/pulls") if world.pulls_paged => (
            ok,
            json!([pull(10, "elsewhere", false), pull(12, "aai/fix", false)]),
            None,
        ),
        ("GET", "/repos/acme/widgets/pulls") => (
            ok,
            json!([pull(12, "aai/fix", false), pull(13, "other", false)]),
            None,
        ),
        ("GET", "/repos/acme/widgets/pulls/12") => (ok, pull(12, "aai/fix", world.merged), None),
        ("POST", "/repos/acme/widgets/issues/12/labels") => (
            ok,
            json!([{"id": 4, "name": "ai", "color": "00ff00"}]),
            None,
        ),
        ("POST", "/repos/acme/widgets/pulls/12/requested_reviewers") => (
            StatusCode::CREATED,
            json!([{"id": 1, "user": user("carol", 10), "state": "REQUEST_REVIEW", "body": "", "commit_id": "abc123"}]),
            None,
        ),
        ("POST", "/repos/acme/widgets/pulls/12/merge") if world.merge_refused => (
            StatusCode::METHOD_NOT_ALLOWED,
            json!({"message": "Please try again later", "url": ""}),
            None,
        ),
        ("POST", "/repos/acme/widgets/pulls/12/merge") => {
            world.merged = true;
            (ok, Value::Null, None)
        }
        ("GET", "/repos/acme/widgets/pulls/12/reviews") => (
            ok,
            json!([
                {"id": 1, "user": user("carol", 10), "state": "APPROVED", "body": "ok", "commit_id": "abc123", "submitted_at": T, "dismissed": false},
                {"id": 2, "user": user("dan", 11), "state": "REQUEST_CHANGES", "body": "no", "commit_id": "abc123", "submitted_at": T, "dismissed": false},
                {"id": 3, "user": user("eve", 12), "state": "APPROVED", "body": "", "commit_id": "old", "submitted_at": T, "dismissed": true},
                {"id": 4, "user": user("fay", 13), "state": "REQUEST_REVIEW", "body": "", "commit_id": "abc123", "submitted_at": null, "dismissed": false}
            ]),
            None,
        ),
        ("GET", "/repos/acme/widgets/commits/abc123/status")
        | ("GET", "/repos/acme/widgets/commits/main/status") => (
            ok,
            json!({"state": "failure", "sha": "abc123", "total_count": 3, "statuses": [
                {"id": 1, "status": "success", "context": "ci / build (push)", "target_url": "https://forge.test/acme/widgets/actions/runs/4", "description": "Successful"},
                {"id": 2, "status": "failure", "context": "ci / test (push)", "target_url": "https://forge.test/acme/widgets/actions/runs/4/jobs/1", "description": "Failing"},
                {"id": 3, "status": "warning", "context": "lint", "target_url": "", "description": ""}
            ]}),
            None,
        ),
        ("GET", "/repos/acme/widgets/branches/main") => (
            ok,
            json!({"name": "main", "protected": true, "required_approvals": 2, "enable_status_check": true,
                   "status_check_contexts": ["ci / test (push)"], "user_can_push": false, "user_can_merge": true,
                   "effective_branch_protection_name": "main"}),
            None,
        ),
        ("GET", "/repos/acme/widgets/branch_protections/main") if world.protection_readable => (
            ok,
            json!({"rule_name": "main", "branch_name": "main", "enable_status_check": true,
                   "status_check_contexts": ["ci / test (push)"], "required_approvals": 2,
                   "block_on_outdated_branch": true, "apply_to_admins": true}),
            None,
        ),
        ("GET", "/repos/acme/widgets/branch_protections/main") => (
            StatusCode::FORBIDDEN,
            json!({"message": "Must be an admin", "url": ""}),
            None,
        ),
        ("GET", "/repos/acme/widgets/actions/runs") if world.no_actions => (
            StatusCode::NOT_FOUND,
            json!({"message": "404 page not found", "url": ""}),
            None,
        ),
        ("GET", "/repos/acme/widgets/actions/runs") => (
            ok,
            json!({"total_count": 1, "workflow_runs": [
                {"id": 4, "title": "Fix the build", "workflow_id": "ci.yml", "index_in_repo": 4, "commit_sha": "abc123",
                 "prettyref": "aai/fix", "event": "push", "status": "failure",
                 "html_url": "https://forge.test/acme/widgets/actions/runs/4", "created": T, "updated": T}
            ]}),
            None,
        ),
        _ => (
            StatusCode::NOT_FOUND,
            json!({"message": "The target couldn't be found.", "url": ""}),
            None,
        ),
    }
}

async fn handle(
    state: Fake,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let mut world = state.0.lock().unwrap();
    let seen = Seen {
        method: method.to_string(),
        path: uri.path().to_string(),
        query: uri.query().unwrap_or_default().to_string(),
        authorization: headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string(),
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    };
    world.seen.push(seen.clone());
    if seen.authorization != format!("token {TOKEN}") {
        return (
            StatusCode::UNAUTHORIZED,
            axum::Json(json!({"message": "user does not exist [uid: 0, name: ]", "url": ""})),
        )
            .into_response();
    }
    let (status, json, link) = answer(&mut world, &method, &seen.path, &seen.query);
    let mut resp = if json.is_null() {
        status.into_response()
    } else {
        (status, axum::Json(json)).into_response()
    };
    if let Some(link) = link {
        resp.headers_mut().insert("link", link.parse().unwrap());
    }
    resp
}

async fn setup() -> (Fake, ForgejoProvider) {
    let fake = Fake::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    fake.0.lock().unwrap().base = base.clone();
    let state = fake.clone();
    let app = Router::new().fallback(move |m: Method, u: Uri, h: HeaderMap, b: Bytes| {
        handle(state.clone(), m, u, h, b)
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let api = forgejo_api_base(&base).unwrap();
    (fake, ForgejoProvider::new(&api, TOKEN).unwrap())
}

fn widgets() -> RepoRef {
    RepoRef::new("acme", "widgets")
}

#[tokio::test]
async fn authenticates_with_the_token_header_and_never_leaks_it() {
    let (fake, p) = setup().await;
    let me = p.authenticated_user().await.unwrap();
    assert_eq!((me.login.as_str(), me.id), ("ada", 3));
    assert_eq!(p.kind(), ProviderKind::Forgejo);
    let seen = fake.last("/api/v1/user");
    assert_eq!(seen.authorization, format!("token {TOKEN}"));

    let wrong = "ffffffffffffffffffffffffffffffffffffffff";
    let bad = ForgejoProvider::new(&forgejo_api_base(&fake.base()).unwrap(), wrong).unwrap();
    let err = bad.authenticated_user().await.unwrap_err();
    assert!(matches!(err, GitError::Auth(_)), "{err:?}");
    assert!(!format!("{err} {err:?}").contains(wrong));
    assert!(matches!(
        ForgejoProvider::new("https://forge.test/api/v1", " "),
        Err(GitError::MissingCredential(_))
    ));
}

#[tokio::test]
async fn repositories_page_through_the_link_header() {
    let (fake, p) = setup().await;
    let first = p
        .list_repositories(&RepoQuery {
            per_page: Some(2),
            ..RepoQuery::default()
        })
        .await
        .unwrap();
    let names: Vec<_> = first.items.iter().map(|r| r.full_name.as_str()).collect();
    assert_eq!(names, ["ada/personal", "acme/widgets"]);
    assert!(first.items[1].private && first.items[1].can_push);
    let q = fake.last("/user/repos").query;
    assert!(
        q.contains("order_by=recentupdate") && q.contains("limit=2"),
        "{q}"
    );

    let second = p
        .list_repositories(&RepoQuery {
            cursor: first.next,
            ..RepoQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(second.items[0].full_name, "acme/site");
    assert!(second.next.is_none() && !second.items[0].can_push);

    let org = p
        .list_repositories(&RepoQuery {
            org: Some("acme".into()),
            per_page: Some(500),
            ..RepoQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(org.items.len(), 1);
    // Forgejo's default page cap.
    assert!(fake.last("/orgs/acme/repos").query.contains("limit=50"));
}

#[tokio::test]
async fn issues_need_every_label_and_leave_pull_requests_out() {
    let (fake, p) = setup().await;
    let list = p
        .list_issues(
            &widgets(),
            &IssueQuery {
                labels: vec!["bug".into(), "aai".into()],
                ..IssueQuery::default()
            },
        )
        .await
        .unwrap();
    let numbers: Vec<u64> = list.page.items.iter().map(|i| i.number).collect();
    assert_eq!(numbers, [1]);
    let q = fake.last("/repos/acme/widgets/issues").query;
    assert!(
        q.contains("type=issues")
            && q.contains("sort=leastupdate")
            && q.contains("labels=bug%2Caai"),
        "{q}"
    );
    assert_eq!(list.page.items[0].title.as_untrusted(), "issue 1");
}

#[tokio::test]
async fn a_pull_request_is_opened_with_labels_reviewers_and_draft_marker() {
    let (fake, p) = setup().await;
    let pr = p
        .create_pull_request(
            &widgets(),
            &NewPullRequest {
                title: "Fix the build".into(),
                body: "Why".into(),
                head: "aai/fix".into(),
                base: "main".into(),
                draft: true,
                labels: vec!["ai".into()],
                reviewers: vec!["carol".into()],
            },
        )
        .await
        .unwrap();
    assert_eq!(pr.number, 12);
    assert_eq!(pr.labels, ["ai"]);
    assert_eq!(pr.requested_reviewers, ["carol"]);
    let sent = fake.writes("POST", "/repos/acme/widgets/pulls");
    assert_eq!(
        sent.last().unwrap(),
        &json!({"title": "WIP: Fix the build", "body": "Why", "head": "aai/fix", "base": "main"})
    );
    assert_eq!(
        fake.writes("POST", "/issues/12/labels"),
        [json!({"labels": ["ai"]})]
    );
    assert_eq!(
        fake.writes("POST", "/pulls/12/requested_reviewers"),
        [json!({"reviewers": ["carol"]})]
    );

    // A head filter the server may ignore is applied here too.
    let found = p
        .list_pull_requests(
            &widgets(),
            &PullQuery {
                head: Some("acme:aai/fix".into()),
                ..PullQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(found.items.len(), 1);
    // Only parameters of Forgejo's published `repoListPullRequests`.
    let asked = fake.last("/pulls").query;
    assert!(
        !asked.contains("head=") && !asked.contains("base="),
        "{asked}"
    );
    assert!(asked.contains("state=open"), "{asked}");
}

#[tokio::test]
async fn a_pull_request_on_a_later_page_is_found_by_its_branch() {
    let (fake, p) = setup().await;
    fake.0.lock().unwrap().pulls_paged = true;
    let found = p
        .list_pull_requests(
            &widgets(),
            &PullQuery {
                head: Some("acme:aai/fix".into()),
                ..PullQuery::default()
            },
        )
        .await
        .unwrap();
    let numbers: Vec<u64> = found.items.iter().map(|pr| pr.number).collect();
    assert_eq!(numbers, [12]);
    assert!(found.next.is_none(), "every page was read");
    let pages: Vec<String> = fake
        .0
        .lock()
        .unwrap()
        .seen
        .iter()
        .filter(|s| s.path.ends_with("/pulls"))
        .map(|s| s.query.clone())
        .collect();
    assert_eq!(pages.len(), 2, "{pages:?}");
    assert!(pages[1].contains("page=2"), "{pages:?}");

    // Without a branch, one page is one page: the caller pages on.
    let first = p
        .list_pull_requests(&widgets(), &PullQuery::default())
        .await
        .unwrap();
    assert_eq!(first.items.len(), 2);
    assert!(first.next.is_some());
}

#[tokio::test]
async fn a_server_without_actions_leaves_that_right_unknown() {
    let (fake, p) = setup().await;
    fake.0.lock().unwrap().no_actions = true;
    assert_eq!(
        p.probe_right(&widgets(), TokenRight::Actions)
            .await
            .unwrap(),
        RightState::Unknown
    );
    // The other rights are still established.
    assert_eq!(
        p.probe_right(&widgets(), TokenRight::Contents)
            .await
            .unwrap(),
        RightState::Granted
    );
}

#[tokio::test]
async fn statuses_are_the_checks_and_nothing_is_unread() {
    let (_fake, p) = setup().await;
    let checks = p.pull_request_checks(&widgets(), "abc123").await.unwrap();
    assert!(checks.unread.is_empty());
    assert_eq!(
        checks.state_of("ci / build (push)"),
        Some(CheckState::Success)
    );
    assert_eq!(
        checks.state_of("ci / test (push)"),
        Some(CheckState::Failure)
    );
    assert_eq!(checks.state_of("lint"), Some(CheckState::Neutral));
    assert!(
        checks
            .checks
            .iter()
            .all(|c| c.source == CheckSource::Status)
    );
    assert_eq!(checks.checks[2].url, None);
}

#[tokio::test]
async fn reviews_merge_and_protection() {
    let (fake, p) = setup().await;
    let reviews = p.pull_request_reviews(&widgets(), 12).await.unwrap();
    let states: Vec<_> = reviews
        .iter()
        .map(|r| (r.reviewer.as_str(), r.state))
        .collect();
    assert_eq!(
        states,
        [
            ("carol", ReviewState::Approved),
            ("dan", ReviewState::ChangesRequested),
            ("eve", ReviewState::Dismissed),
        ]
    );

    fake.0.lock().unwrap().merge_refused = true;
    let refused = p
        .merge_pull_request(&widgets(), 12, &MergeRequest::default())
        .await
        .unwrap_err();
    assert!(matches!(refused, GitError::Conflict(_)), "{refused:?}");

    fake.0.lock().unwrap().merge_refused = false;
    let merged = p
        .merge_pull_request(
            &widgets(),
            12,
            &MergeRequest {
                strategy: MergeStrategy::Squash,
                expected_head_sha: Some("abc123".into()),
                commit_title: Some("Fix".into()),
                commit_message: None,
            },
        )
        .await
        .unwrap();
    assert!(merged.merged);
    assert_eq!(merged.sha.as_deref(), Some("m3rg3d"));
    assert_eq!(
        fake.writes("POST", "/pulls/12/merge").last().unwrap(),
        &json!({"Do": "squash", "head_commit_id": "abc123", "MergeTitleField": "Fix"})
    );

    // Without admin rights: what the branch says, details unknown.
    let seen = p.branch_protection(&widgets(), "main").await.unwrap();
    assert!(seen.protected && !seen.details_available);
    assert_eq!(seen.required_checks, ["ci / test (push)"]);
    assert_eq!(seen.required_approving_reviews, 2);
    fake.0.lock().unwrap().protection_readable = true;
    let full = p.branch_protection(&widgets(), "main").await.unwrap();
    assert!(full.details_available && full.strict_checks && full.enforce_admins);
}

#[tokio::test]
async fn rights_are_probed_without_changing_anything() {
    let (fake, p) = setup().await;
    for right in [
        TokenRight::Contents,
        TokenRight::PullRequests,
        TokenRight::Issues,
    ] {
        assert_eq!(
            p.probe_right(&widgets(), right).await.unwrap(),
            RightState::Granted,
            "{right:?}"
        );
    }
    assert_eq!(
        p.probe_right(&widgets(), TokenRight::Statuses)
            .await
            .unwrap(),
        RightState::Granted
    );
    assert_eq!(
        p.probe_right(&widgets(), TokenRight::Actions)
            .await
            .unwrap(),
        RightState::Granted
    );
    // Every write probe was an empty body.
    assert!(
        fake.0
            .lock()
            .unwrap()
            .seen
            .iter()
            .filter(|s| s.method == "POST")
            .all(|s| s.body == json!({}))
    );

    fake.0.lock().unwrap().lacks = vec!["issue"];
    assert_eq!(
        p.probe_right(&widgets(), TokenRight::Issues).await.unwrap(),
        RightState::Missing
    );
    assert_eq!(
        p.probe_right(&widgets(), TokenRight::Contents)
            .await
            .unwrap(),
        RightState::Granted
    );
    fake.0.lock().unwrap().lacks = vec!["repository"];
    assert_eq!(
        p.probe_right(&widgets(), TokenRight::Actions)
            .await
            .unwrap(),
        RightState::Missing
    );
}

#[tokio::test]
async fn assigning_keeps_who_is_there_and_runs_and_releases_are_honest() {
    let (fake, p) = setup().await;
    p.assign(&widgets(), 5, &["dan".into(), "Carol".into()])
        .await
        .unwrap();
    assert_eq!(
        fake.writes("PATCH", "/issues/5"),
        [json!({"assignees": ["carol", "dan"]})]
    );

    let runs = p
        .list_workflow_runs(
            &widgets(),
            &WorkflowRunQuery {
                branch: Some("aai/fix".into()),
                ..WorkflowRunQuery::default()
            },
        )
        .await
        .unwrap();
    let run = &runs.items[0];
    assert_eq!(
        (
            run.head_sha.as_str(),
            run.head_branch.as_deref(),
            run.conclusion.as_deref()
        ),
        ("abc123", Some("aai/fix"), Some("failure"))
    );
    assert!(
        fake.last("/actions/runs")
            .query
            .contains("ref=refs%2Fheads%2Faai%2Ffix")
    );

    let notes = p
        .create_release(
            &widgets(),
            &NewRelease {
                tag_name: "v1".into(),
                generate_notes: true,
                ..NewRelease::default()
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(notes, GitError::Unsupported(_)));
    assert!(fake.writes("POST", "/releases").is_empty());
}
