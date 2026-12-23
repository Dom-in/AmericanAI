//! A loopback stand-in for the GitHub endpoints the CI watch reads (pulls,
//! workflow runs, jobs, job logs with their redirect, check runs), with ETags.
//! github.com is never contacted.
//!
//! [`fake_forgejo`] serves the Forgejo routes instead (under `/api/v1`, with
//! the response shapes of Forgejo's swagger file) and answers every other
//! path with 404, so a GitHub-only question shows up in the requests.
#![allow(dead_code)]

use axum::Router;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub const TOKEN: &str = "ghp_CIWATCHtestTOKENciwatchTESTtoken000";

#[derive(Debug, Clone)]
pub struct Seen {
    pub path: String,
    pub query: String,
    pub auth: Option<String>,
    pub if_none_match: Option<String>,
    pub range: Option<String>,
    pub status: u16,
}

/// Queued failure responses: status, headers, body.
type FailNext = Vec<(u16, Vec<(&'static str, String)>, String)>;

#[derive(Default)]
pub struct Inner {
    pub base: String,
    /// Bumped on every change; the ETag of every resource.
    pub version: u64,
    pub pr_open: bool,
    pub head_sha: String,
    pub runs: Vec<Value>,
    pub jobs: HashMap<u64, Vec<Value>>,
    pub logs: HashMap<u64, String>,
    pub checks: Vec<Value>,
    pub reviews: Vec<Value>,
    pub comments: Vec<Value>,
    /// Answer check runs like GitHub does for a fine-grained token.
    pub checks_forbidden: bool,
    pub statuses: Vec<Value>,
    pub statuses_forbidden: bool,
    /// The reason given instead of a missing right.
    pub refusal: Option<&'static str>,
    /// `GET /users/{login}`: lower-case login to id.
    pub users: HashMap<String, i64>,
    /// Serve whole logs even when a Range is asked for.
    pub ignore_range: bool,
    pub fail_next: FailNext,
    pub requests: Vec<Seen>,
    /// Forgejo: `Authorization: token …` instead of `Bearer …`.
    pub forgejo: bool,
    /// Forgejo: the line comments of each review.
    pub review_comments: HashMap<u64, Vec<Value>>,
}

#[derive(Clone, Default)]
pub struct Fake(pub Arc<Mutex<Inner>>);

impl Fake {
    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }
    pub fn base(&self) -> String {
        self.lock().base.clone()
    }
    pub fn change(&self, f: impl FnOnce(&mut Inner)) {
        let mut s = self.lock();
        f(&mut s);
        s.version += 1;
    }
    pub fn count(&self, path_contains: &str) -> usize {
        self.lock()
            .requests
            .iter()
            .filter(|r| r.path.contains(path_contains))
            .count()
    }
    pub fn not_modified(&self) -> usize {
        self.lock()
            .requests
            .iter()
            .filter(|r| r.status == 304)
            .count()
    }
    pub fn requests(&self) -> Vec<Seen> {
        self.lock().requests.clone()
    }
}

pub fn run(id: u64, sha: &str, status: &str, conclusion: Option<&str>, attempt: u32) -> Value {
    json!({"id": id, "name": "CI", "head_sha": sha, "event": "pull_request", "status": status,
           "conclusion": conclusion, "run_attempt": attempt})
}

pub fn job(id: u64, run_id: u64, name: &str, conclusion: &str, failed_step: Option<&str>) -> Value {
    let mut steps = vec![json!({"name": "Checkout", "number": 1, "conclusion": "success"})];
    if let Some(s) = failed_step {
        steps.push(json!({"name": s, "number": 2, "conclusion": "failure"}));
    }
    json!({"id": id, "run_id": run_id, "name": name, "status": "completed", "conclusion": conclusion,
           "runner_name": "GitHub Actions 1", "steps": steps})
}

fn etag(v: u64) -> String {
    format!("\"v{v}\"")
}

fn header(h: &HeaderMap, k: &str) -> Option<String> {
    h.get(k).and_then(|v| v.to_str().ok()).map(str::to_string)
}

/// Record the request; answer canned failures and conditional 304s.
fn gate(s: &Fake, req: &Request, conditional: bool) -> Result<String, Response> {
    let h = req.headers();
    let mut st = s.lock();
    let seen = |status| Seen {
        path: req.uri().path().to_string(),
        query: req.uri().query().unwrap_or("").to_string(),
        auth: header(h, "authorization"),
        if_none_match: header(h, "if-none-match"),
        range: header(h, "range"),
        status,
    };
    let scheme = if st.forgejo { "token" } else { "Bearer" };
    if !req.uri().path().starts_with("/blob/")
        && header(h, "authorization").as_deref() != Some(&format!("{scheme} {TOKEN}"))
    {
        st.requests.push(seen(401));
        return Err((StatusCode::UNAUTHORIZED, r#"{"message":"Bad credentials"}"#).into_response());
    }
    if !st.fail_next.is_empty() {
        let (code, headers, body) = st.fail_next.remove(0);
        st.requests.push(seen(code));
        let mut resp = (StatusCode::from_u16(code).unwrap(), body).into_response();
        for (k, v) in headers {
            resp.headers_mut().insert(k, v.parse().unwrap());
        }
        return Err(resp);
    }
    let tag = etag(st.version);
    if conditional && header(h, "if-none-match").as_deref() == Some(tag.as_str()) {
        st.requests.push(seen(304));
        return Err(StatusCode::NOT_MODIFIED.into_response());
    }
    st.requests.push(seen(200));
    Ok(tag)
}

fn json_with_etag(tag: String, body: Value) -> Response {
    let mut r = axum::Json(body).into_response();
    r.headers_mut().insert("etag", tag.parse().unwrap());
    r
}

async fn pull(
    State(s): State<Fake>,
    Path((_o, _r, n)): Path<(String, String, u64)>,
    req: Request,
) -> Response {
    let tag = match gate(&s, &req, true) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let st = s.lock();
    let state = if st.pr_open { "open" } else { "closed" };
    json_with_etag(
        tag,
        json!({"number": n, "state": state, "merged": false, "head": {"sha": st.head_sha, "ref": "agent/x"}}),
    )
}

async fn runs(State(s): State<Fake>, req: Request) -> Response {
    let tag = match gate(&s, &req, true) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let q = req.uri().query().unwrap_or("").to_string();
    let sha = q
        .split('&')
        .find_map(|p| p.strip_prefix("head_sha="))
        .unwrap_or("")
        .to_string();
    let st = s.lock();
    let list: Vec<Value> = st
        .runs
        .iter()
        .filter(|r| r["head_sha"] == sha.as_str())
        .cloned()
        .collect();
    json_with_etag(
        tag,
        json!({"total_count": list.len(), "workflow_runs": list}),
    )
}

fn refused(s: &Fake) -> Response {
    let reason = s
        .lock()
        .refusal
        .unwrap_or("Resource not accessible by personal access token");
    (
        StatusCode::FORBIDDEN,
        axum::Json(json!({"message": reason})),
    )
        .into_response()
}

async fn statuses(State(s): State<Fake>, req: Request) -> Response {
    if s.lock().statuses_forbidden {
        return refused(&s);
    }
    let tag = match gate(&s, &req, true) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let st = s.lock();
    json_with_etag(tag, json!({"state": "pending", "statuses": st.statuses}))
}

async fn checks(State(s): State<Fake>, req: Request) -> Response {
    if s.lock().checks_forbidden {
        return refused(&s);
    }
    let tag = match gate(&s, &req, true) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let st = s.lock();
    json_with_etag(
        tag,
        json!({"total_count": st.checks.len(), "check_runs": st.checks}),
    )
}

async fn user(State(s): State<Fake>, Path(login): Path<String>, req: Request) -> Response {
    let tag = match gate(&s, &req, true) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let kind = if login == "acme" {
        "Organization"
    } else {
        "User"
    };
    match s.lock().users.get(&login.to_lowercase()) {
        Some(id) => json_with_etag(tag, json!({"login": login, "id": id, "type": kind})),
        None => (StatusCode::NOT_FOUND, r#"{"message":"Not Found"}"#).into_response(),
    }
}

/// One page (`per_page`, `page`) of a list, like GitHub.
fn page(items: &[Value], query: &str) -> Value {
    let number = |key: &str| {
        query.split('&').find_map(|p| {
            p.strip_prefix(key)?
                .strip_prefix('=')?
                .parse::<usize>()
                .ok()
        })
    };
    let per = number("per_page").or_else(|| number("limit")).unwrap_or(30);
    let skip = (number("page").unwrap_or(1) - 1) * per;
    items.iter().skip(skip).take(per).cloned().collect()
}

async fn reviews(State(s): State<Fake>, req: Request) -> Response {
    let tag = match gate(&s, &req, true) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let body = page(&s.lock().reviews, req.uri().query().unwrap_or(""));
    json_with_etag(tag, body)
}

async fn comments(State(s): State<Fake>, req: Request) -> Response {
    let tag = match gate(&s, &req, true) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let body = page(&s.lock().comments, req.uri().query().unwrap_or(""));
    json_with_etag(tag, body)
}

async fn jobs(
    State(s): State<Fake>,
    Path((_o, _r, id)): Path<(String, String, u64)>,
    req: Request,
) -> Response {
    let tag = match gate(&s, &req, false) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let st = s.lock();
    let list = st.jobs.get(&id).cloned().unwrap_or_default();
    json_with_etag(tag, json!({"total_count": list.len(), "jobs": list}))
}

async fn job_logs(
    State(s): State<Fake>,
    Path((_o, _r, id)): Path<(String, String, u64)>,
    req: Request,
) -> Response {
    if let Err(r) = gate(&s, &req, false) {
        return r;
    }
    let base = s.base();
    // Like GitHub: a redirect to signed storage.
    let mut r = StatusCode::FOUND.into_response();
    r.headers_mut().insert(
        "location",
        format!("{base}/blob/{id}?sig=SECRETSIG").parse().unwrap(),
    );
    r
}

async fn blob(State(s): State<Fake>, Path(id): Path<u64>, req: Request) -> Response {
    if let Err(r) = gate(&s, &req, false) {
        return r;
    }
    let st = s.lock();
    let Some(log) = st.logs.get(&id).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let range = header(req.headers(), "range");
    let want = range
        .as_deref()
        .and_then(|r| r.strip_prefix("bytes=-"))
        .and_then(|n| n.parse::<usize>().ok());
    match want {
        Some(n) if !st.ignore_range && n < log.len() => {
            let tail = log.as_bytes()[log.len() - n..].to_vec();
            (StatusCode::PARTIAL_CONTENT, tail).into_response()
        }
        _ => (StatusCode::OK, log).into_response(),
    }
}

/// A Forgejo `ActionRun`.
pub fn forgejo_run(id: u64, sha: &str, status: &str) -> Value {
    json!({"id": id, "title": "Fix things", "workflow_id": "ci.yml", "commit_sha": sha,
           "event": "pull_request", "status": status, "need_approval": false,
           "html_url": format!("https://forge.test/acme/widgets/actions/runs/{id}")})
}

/// A Forgejo `CommitStatus`; `run` makes it one written by Forgejo Actions.
pub fn forgejo_status(context: &str, status: &str, description: &str, run: Option<u64>) -> Value {
    let url = match run {
        Some(r) => format!("https://forge.test/acme/widgets/actions/runs/{r}/jobs/0"),
        None => "https://ci.example/build/9".into(),
    };
    json!({"id": 1, "context": context, "status": status, "description": description,
           "target_url": url, "created_at": "2026-12-20T10:00:00Z"})
}

async fn forgejo_runs(State(s): State<Fake>, req: Request) -> Response {
    let tag = match gate(&s, &req, false) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let q = req.uri().query().unwrap_or("").to_string();
    let sha = q
        .split('&')
        .find_map(|p| p.strip_prefix("head_sha="))
        .unwrap_or("")
        .to_string();
    let st = s.lock();
    let list: Vec<Value> = st
        .runs
        .iter()
        .filter(|r| r["commit_sha"] == sha.as_str())
        .cloned()
        .collect();
    json_with_etag(
        tag,
        json!({"total_count": list.len(), "workflow_runs": list}),
    )
}

async fn forgejo_statuses(State(s): State<Fake>, req: Request) -> Response {
    if s.lock().statuses_forbidden {
        return refused(&s);
    }
    let tag = match gate(&s, &req, false) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let st = s.lock();
    let list = page(&st.statuses, req.uri().query().unwrap_or(""));
    json_with_etag(
        tag,
        json!({"state": "pending", "sha": st.head_sha, "total_count": st.statuses.len(), "statuses": list}),
    )
}

async fn forgejo_review_comments(
    State(s): State<Fake>,
    Path((_o, _r, _n, id)): Path<(String, String, u64, u64)>,
    req: Request,
) -> Response {
    let tag = match gate(&s, &req, false) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let list = s
        .lock()
        .review_comments
        .get(&id)
        .cloned()
        .unwrap_or_default();
    json_with_etag(tag, Value::Array(list))
}

async fn forgejo_user(State(s): State<Fake>, Path(login): Path<String>, req: Request) -> Response {
    let tag = match gate(&s, &req, false) {
        Ok(t) => t,
        Err(r) => return r,
    };
    match s.lock().users.get(&login.to_lowercase()) {
        Some(id) => json_with_etag(tag, json!({"login": login, "id": id, "full_name": ""})),
        None => (
            StatusCode::NOT_FOUND,
            r#"{"message":"user does not exist"}"#,
        )
            .into_response(),
    }
}

/// Anything Forgejo does not serve: recorded, then 404.
async fn not_forgejo(State(s): State<Fake>, req: Request) -> Response {
    let mut st = s.lock();
    st.requests.push(Seen {
        path: req.uri().path().to_string(),
        query: req.uri().query().unwrap_or("").to_string(),
        auth: header(req.headers(), "authorization"),
        if_none_match: None,
        range: None,
        status: 404,
    });
    (StatusCode::NOT_FOUND, r#"{"message":"not found"}"#).into_response()
}

pub async fn fake_forgejo() -> Fake {
    let fake = Fake::default();
    {
        let mut st = fake.lock();
        st.pr_open = true;
        st.forgejo = true;
    }
    let api = Router::new()
        .route("/repos/{o}/{r}/pulls/{n}", get(pull))
        .route("/repos/{o}/{r}/pulls/{n}/reviews", get(reviews))
        .route(
            "/repos/{o}/{r}/pulls/{n}/reviews/{id}/comments",
            get(forgejo_review_comments),
        )
        .route("/repos/{o}/{r}/actions/runs", get(forgejo_runs))
        .route("/repos/{o}/{r}/commits/{sha}/status", get(forgejo_statuses))
        .route("/users/{login}", get(forgejo_user))
        .with_state(fake.clone());
    let app = Router::new()
        .nest("/api/v1", api)
        .fallback(not_forgejo)
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    fake.lock().base = format!("http://{addr}/api/v1");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    fake
}

/// Requests for paths Forgejo does not serve (GitHub's questions).
pub fn foreign_requests(fake: &Fake) -> Vec<String> {
    fake.requests()
        .into_iter()
        .filter(|r| r.status == 404)
        .map(|r| r.path)
        .collect()
}

pub async fn fake_github() -> Fake {
    let fake = Fake::default();
    fake.lock().pr_open = true;
    let app = Router::new()
        .route("/repos/{o}/{r}/pulls/{n}", get(pull))
        .route("/repos/{o}/{r}/pulls/{n}/reviews", get(reviews))
        .route("/repos/{o}/{r}/pulls/{n}/comments", get(comments))
        .route("/repos/{o}/{r}/actions/runs", get(runs))
        .route("/repos/{o}/{r}/actions/runs/{id}/jobs", get(jobs))
        .route("/repos/{o}/{r}/actions/jobs/{id}/logs", get(job_logs))
        .route("/repos/{o}/{r}/commits/{sha}/check-runs", get(checks))
        .route("/repos/{o}/{r}/commits/{sha}/status", get(statuses))
        .route("/blob/{id}", get(blob))
        .route("/users/{login}", get(user))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    fake.lock().base = format!("http://{addr}");
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    fake
}
pub mod fixture;
