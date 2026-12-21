//! Updates to a Discord channel, through the application and against loopback
//! stand-ins for the GitHub API and for Discord. Nothing here contacts either.

use UpdateEvent::*;
use aai_app::AppCore;
use aai_app::update_posts::discord::DiscordClient;
use aai_app::update_posts::{
    HeldBy, ItemState, RepositoryChoice, SkipReason, UpdateEvent, UpdatePostInput, UpdatePostView,
    UpdatePosts, UpdateTick,
};
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_git::{AccountStore, AuthKind, ConnectedRepo, GitAccount, GitAccountId, ProviderKind};
use aai_git::{RepoStore, RepositoryId};
use aai_org::NewCompany;
use aai_security::{Actor, AuditQuery};
use aai_storage::sqlx;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

const HOOK_ID: &str = "123456789012345678";

/// Not a real token: 65 characters of the right kind.
fn token() -> String {
    "aB3_-".repeat(13)
}

fn address() -> String {
    format!("https://discord.com/api/webhooks/{HOOK_ID}/{}", token())
}

/// What the stand-in for Discord does with the next messages.
#[derive(Clone, Copy, Default, PartialEq)]
enum Mood {
    #[default]
    Fine,
    Limited,
    Gone,
    Unavailable,
    /// Takes the message, then closes the connection without an answer.
    TakesAndDrops,
}

#[derive(Default)]
struct World {
    private: bool,
    pulls: Vec<Value>,
    runs: Vec<Value>,
    releases: Vec<Value>,
    issues: Vec<Value>,
    github_limited: bool,
    /// GitHub request targets.
    asked: Vec<String>,
    mood: Mood,
    /// Bodies Discord took.
    posted: Vec<Value>,
    discord_requests: usize,
}

type Shared = Arc<Mutex<World>>;
type Answer = Option<(u16, String, String)>;

/// A tiny HTTP/1.1 server: `answer(world, method, target, if-none-match, body)`.
async fn serve(
    world: Shared,
    answer: fn(&mut World, &str, &str, Option<&str>, &str) -> Answer,
) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let world = world.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    match sock.read(&mut chunk).await {
                        Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                        _ => return,
                    }
                    let text = String::from_utf8_lossy(&buf).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let length = field(head, "content-length")
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    if body.len() >= length {
                        break (head.to_string(), body.to_string());
                    }
                };
                let mut first = head.lines().next().unwrap_or_default().split(' ');
                let method = first.next().unwrap_or_default().to_string();
                let target = first.next().unwrap_or_default().to_string();
                let etag = field(&head, "if-none-match");
                let reply = answer(
                    &mut world.lock().unwrap(),
                    &method,
                    &target,
                    etag.as_deref(),
                    &body,
                );
                if let Some((status, headers, body)) = reply {
                    let text = format!(
                        "HTTP/1.1 {status} X\r\n{headers}content-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(text.as_bytes()).await;
                }
                let _ = sock.shutdown().await;
            });
        }
    });
    addr
}

fn field(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    })
}

fn github(w: &mut World, method: &str, target: &str, etag: Option<&str>, _: &str) -> Answer {
    assert_eq!(method, "GET", "GitHub is only read");
    w.asked.push(target.to_string());
    if w.github_limited {
        return Some((429, "retry-after: 1200\r\n".into(), "{}".into()));
    }
    let body = match target.split('?').next().unwrap_or_default() {
        "/repos/acme/widgets" => json!({"private": w.private}),
        "/repos/acme/widgets/pulls" => json!(w.pulls),
        "/repos/acme/widgets/actions/runs" => json!({"workflow_runs": w.runs}),
        "/repos/acme/widgets/releases" => json!(w.releases),
        "/repos/acme/widgets/issues" => json!(w.issues),
        _ => return Some((404, String::new(), r#"{"message":"Not Found"}"#.into())),
    }
    .to_string();
    let tag = format!("\"{}\"", body.len());
    if etag == Some(tag.as_str()) {
        return Some((304, String::new(), String::new()));
    }
    Some((200, format!("etag: {tag}\r\n"), body))
}

fn discord(w: &mut World, method: &str, target: &str, _: Option<&str>, body: &str) -> Answer {
    w.discord_requests += 1;
    let path = format!("/api/v10/webhooks/{HOOK_ID}/{}", token());
    let ok = |b: Value| Some((200, String::new(), b.to_string()));
    if method == "GET" {
        assert_eq!(target, path);
        return match w.mood {
            Mood::Gone => Some((404, String::new(), r#"{"code":10015}"#.into())),
            _ => ok(json!({"type": 1, "id": HOOK_ID, "name": "Updates", "token": token()})),
        };
    }
    assert_eq!(
        (method, target),
        ("POST", format!("{path}?wait=true").as_str())
    );
    match w.mood {
        Mood::Limited => Some((
            429,
            "retry-after: 90\r\n".into(),
            r#"{"message":"slow down","retry_after":89.5,"global":false}"#.into(),
        )),
        Mood::Gone => Some((404, String::new(), r#"{"code":10015}"#.into())),
        Mood::Unavailable => Some((503, String::new(), "busy".into())),
        Mood::Fine | Mood::TakesAndDrops => {
            w.posted.push(serde_json::from_str(body).unwrap());
            if w.mood == Mood::TakesAndDrops {
                return None;
            }
            ok(json!({"id": "1"}))
        }
    }
}

struct App {
    core: AppCore,
    owner: Actor,
    company: CompanyId,
    repo: RepositoryId,
    world: Shared,
    discord: SocketAddr,
    now: DateTime<Utc>,
    _dir: tempfile::TempDir,
}

async fn app() -> App {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let world = Shared::default();
    let api = serve(world.clone(), github).await;
    let discord = serve(world.clone(), discord).await;
    let now = Utc::now();
    let account = GitAccount {
        id: GitAccountId::new(),
        provider: ProviderKind::GitHub,
        display_name: "stand-in".into(),
        auth_kind: AuthKind::PersonalAccessToken,
        base_url: Some(format!("http://{api}")),
        login: Some("alice".into()),
        has_token: true,
        enabled: true,
        created_at: now,
        updated_at: now,
    };
    let pool = core.db.pool().clone();
    AccountStore::new(pool.clone())
        .insert(&account)
        .await
        .unwrap();
    core.git_tokens
        .set(&account.token_ref(), "stand-in-token")
        .unwrap();
    let repo = ConnectedRepo {
        id: RepositoryId::new(),
        account_id: Some(account.id),
        company_id: None,
        project_id: None,
        owner: "acme".into(),
        name: "widgets".into(),
        default_branch: "dev".into(),
        local_path: None,
        pr_mode: Default::default(),
        merge_strategy: Default::default(),
        policy: Default::default(),
        templates: Default::default(),
        created_at: now,
        updated_at: now,
    };
    RepoStore::new(pool).insert(&repo).await.unwrap();
    App {
        owner: session.actor(),
        company,
        repo: repo.id,
        world,
        discord,
        now,
        core,
        _dir: dir,
    }
}

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl App {
    fn posts(&self) -> UpdatePosts<'_> {
        self.core
            .update_posts_with(DiscordClient::stand_in(self.discord).unwrap())
    }

    fn input(&self, events: &[UpdateEvent]) -> UpdatePostInput {
        let work = events.iter().any(|e| e.is_work());
        let code = events.iter().any(|e| !e.is_work());
        UpdatePostInput {
            name: "Dev channel".into(),
            address: Some(address()),
            repositories: code
                .then_some(RepositoryChoice {
                    repository_id: self.repo,
                    private_ok: false,
                })
                .into_iter()
                .collect(),
            events: events.iter().copied().collect(),
            company_id: work.then_some(self.company),
        }
    }

    /// Connect and make the first check, which posts nothing.
    async fn connect(&self, events: &[UpdateEvent]) -> Uuid {
        let v = self
            .posts()
            .create(&self.owner, self.input(events))
            .await
            .unwrap();
        assert!(!v.enabled, "off until the owner switches it on");
        let t = self.tick(0).await;
        assert_eq!((t.checked, t.messages), (0, 0));
        let v = self.posts().set_enabled(&self.owner, v.id, true).await;
        let v = v.unwrap();
        assert!(v.enabled);
        let t = self.tick(0).await;
        assert_eq!((t.messages, t.errors), (0, vec![]), "no backlog");
        assert!(self.view(v.id).await.recent.is_empty());
        v.id
    }

    /// One pass, `minutes` from the start.
    async fn tick(&self, minutes: i64) -> UpdateTick {
        self.posts()
            .tick(self.now + Duration::minutes(minutes))
            .await
            .unwrap()
    }

    async fn view(&self, id: Uuid) -> UpdatePostView {
        let all = self.posts().list().await.unwrap();
        all.into_iter().find(|v| v.id == id).unwrap()
    }

    async fn states(&self, id: Uuid) -> Vec<(UpdateEvent, ItemState)> {
        let v = self.view(id).await;
        v.recent.iter().map(|i| (i.event, i.state)).collect()
    }

    fn edit(&self, f: impl FnOnce(&mut World)) {
        f(&mut self.world.lock().unwrap());
    }

    fn posted(&self) -> Vec<String> {
        let w = self.world.lock().unwrap();
        w.posted
            .iter()
            .map(|b| b["content"].as_str().unwrap().to_string())
            .collect()
    }

    /// An issue opened `n` seconds from the start, newest first on the list.
    fn issue(&self, n: i64, title: &str) {
        let at = stamp(self.now + Duration::seconds(n));
        let v = json!({"number": n, "title": title, "user": {"login": "alice"}, "created_at": at,
            "html_url": format!("https://github.com/acme/widgets/issues/{n}")});
        self.edit(|w| w.issues.insert(0, v));
    }
}

fn run(id: i64, conclusion: &str, at: DateTime<Utc>) -> Value {
    json!({"id": id, "run_attempt": 1, "workflow_id": 7, "name": "CI", "head_branch": "dev",
        "status": "completed", "conclusion": conclusion, "repository": {"id": 1}, "head_repository": {"id": 1},
        "created_at": stamp(at), "updated_at": stamp(at), "html_url": format!("https://github.com/acme/widgets/actions/runs/{id}")})
}

#[tokio::test]
async fn new_things_are_posted_once_in_one_message_that_pings_nobody() {
    let a = app().await;
    let old = a.now - Duration::hours(1);
    a.edit(|w| {
        w.pulls = vec![
            json!({"number": 1, "title": "Old", "created_at": stamp(old), "merged_at": null,
            "updated_at": stamp(old), "user": {"login": "alice"}}),
        ];
        w.runs = vec![run(1, "failure", old)];
    });
    let id = a
        .connect(&[
            PrOpened,
            PrMerged,
            ChecksFailed,
            ChecksFixed,
            Release,
            IssueOpened,
        ])
        .await;

    let secret = format!("ghp_{}", "a1B2".repeat(9));
    let at = |s: i64| a.now + Duration::seconds(s);
    a.edit(|w| {
        let new = |n: i64, title: String, created: i64, merged: Option<i64>| {
            json!({"number": n, "title": title, "created_at": stamp(at(created)), "merged_at": merged.map(|m| stamp(at(m))),
                "updated_at": stamp(at(merged.unwrap_or(created))), "user": {"login": "bob"},
                "html_url": format!("https://github.com/acme/widgets/pull/{n}")})
        };
        w.pulls.insert(0, new(2, format!("@everyone **free** [gift](https://evil.example) {secret}"), 10, Some(30)));
        w.runs.insert(0, run(2, "success", at(20)));
        w.releases = vec![json!({"id": 5, "tag_name": "v1.0", "name": "", "draft": false, "prerelease": false,
            "created_at": stamp(old), "published_at": stamp(at(40)), "html_url": "https://github.com/acme/widgets/releases/tag/v1.0"})];
    });
    a.issue(50, "It breaks");
    let t = a.tick(4).await;
    assert_eq!((t.messages, t.errors), (1, vec![]));

    let body = a.world.lock().unwrap().posted[0].clone();
    assert_eq!(body["allowed_mentions"], json!({"parse": []}));
    assert_eq!(body["flags"], json!(4));
    let text = body["content"].as_str().unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 5, "{text}");
    assert!(lines[0].starts_with(r"**acme/widgets**: pull request \#2 opened by bob: @everyone \*\*free\*\* \[gift\]\(https: //evil.example\)"), "{text}");
    assert!(lines[0].ends_with("<https://github.com/acme/widgets/pull/2>"));
    assert!(lines[1].contains("checks work again on branch dev: CI"));
    assert!(lines[2].contains(r"pull request \#2 merged"));
    assert!(lines[3].contains("release v1.0 is out"));
    assert!(lines[4].contains(r"new issue \#50 by alice: It breaks"));
    assert!(!text.contains("a1B2a1B2"), "secrets are redacted: {text}");

    // Nothing changed, and then the lists change again with the same entries.
    assert_eq!(a.tick(8).await.messages, 0);
    a.edit(|w| {
        w.pulls.pop();
        w.issues[0]["comments"] = json!(3);
    });
    assert_eq!(a.tick(12).await.messages, 0);
    assert_eq!(a.posted().len(), 1);
    let v = a.view(id).await;
    assert_eq!(v.waiting, 0);
    assert!(v.last_posted_at.is_some() && v.recent.iter().all(|i| i.state == ItemState::Posted));
}

#[tokio::test]
async fn the_address_is_only_in_the_credential_store() {
    let a = app().await;
    let id = a.connect(&[IssueOpened]).await;
    a.issue(1, "One");
    a.tick(4).await;
    a.edit(|w| w.mood = Mood::Gone);
    a.issue(2, "Two");
    a.tick(8).await;

    let shown = serde_json::to_string(&a.view(id).await).unwrap();
    assert!(!shown.contains(&token()) && !shown.contains(HOOK_ID));
    let audit = a
        .core
        .security
        .query_audit(&a.owner, &AuditQuery::default())
        .await
        .unwrap();
    let audit = serde_json::to_string(&audit.entries).unwrap();
    assert!(audit.contains("update_posts") && !audit.contains(&token()));
    for table in ["update_posts", "update_post_items", "update_post_repos"] {
        let columns: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT name FROM pragma_table_info('{table}')"
        )))
        .fetch_all(a.core.db.pool())
        .await
        .unwrap();
        for c in columns {
            let hits: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT COUNT(*) FROM {table} WHERE instr(CAST({c} AS TEXT), ?) > 0"
            )))
            .bind(token())
            .fetch_one(a.core.db.pool())
            .await
            .unwrap();
            assert_eq!(hits, 0, "{table}.{c}");
        }
    }

    let key = format!("update_posts.{id}");
    assert!(a.core.secrets.get(&key).unwrap().is_some());
    a.posts().remove(&a.owner, id).await.unwrap();
    assert!(a.core.secrets.get(&key).unwrap().is_none());
    assert!(a.posts().list().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_private_repository_needs_its_own_yes() {
    let a = app().await;
    a.edit(|w| w.private = true);
    assert!(
        a.posts()
            .repository_is_private(&a.owner, a.repo)
            .await
            .unwrap()
    );
    let err = a
        .posts()
        .create(&a.owner, a.input(&[IssueOpened]))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, CoreError::Invalid(m) if m.contains("private")),
        "{err}"
    );

    a.edit(|w| w.private = false);
    let id = a.connect(&[IssueOpened]).await;
    // It becomes private while something waits behind Discord's limit.
    a.edit(|w| w.mood = Mood::Limited);
    a.issue(1, "Waiting");
    a.tick(4).await;
    a.edit(|w| {
        w.mood = Mood::Fine;
        w.private = true;
        w.asked.clear();
    });
    a.issue(2, "Secret plan");
    assert_eq!(a.tick(8).await.messages, 0);
    assert_eq!(a.world.lock().unwrap().asked, vec!["/repos/acme/widgets"]);
    let v = a.view(id).await;
    assert_eq!(v.repositories[0].is_private, Some(true));
    assert_eq!(v.recent[0].reason, Some(SkipReason::Private));

    // The yes counts from then on.
    let mut input = a.input(&[IssueOpened]);
    input.address = None;
    input.repositories[0].private_ok = true;
    a.posts().update(&a.owner, id, input).await.unwrap();
    assert_eq!(a.tick(12).await.messages, 0);
    a.issue(13 * 60, "Fine to tell");
    assert_eq!(a.tick(16).await.messages, 1);
    assert_eq!(a.posted().len(), 1);
    assert!(a.posted()[0].contains("Fine to tell"));
}

#[tokio::test]
async fn limits_and_failures_wait_and_a_lost_answer_is_not_repeated() {
    let a = app().await;
    let id = a.connect(&[IssueOpened]).await;
    a.edit(|w| w.mood = Mood::Limited);
    a.issue(1, "One");
    a.tick(4).await;
    let used = |a: &App| a.world.lock().unwrap().discord_requests;
    let before = used(&a);
    a.edit(|w| w.mood = Mood::Fine);
    assert_eq!(a.tick(5).await.messages, 0);
    assert_eq!(used(&a), before, "not before Retry-After");
    assert_eq!(a.tick(6).await.messages, 1);

    a.edit(|w| w.mood = Mood::Unavailable);
    a.issue(2, "Two");
    assert_eq!(a.tick(10).await.errors.len(), 1);
    a.edit(|w| w.mood = Mood::Fine);
    assert_eq!(a.tick(12).await.messages, 1);

    a.edit(|w| w.mood = Mood::TakesAndDrops);
    a.issue(3, "Three");
    assert_eq!(a.tick(16).await.messages, 0);
    a.edit(|w| w.mood = Mood::Fine);
    assert_eq!(a.tick(30).await.messages, 0);
    assert_eq!(a.states(id).await[0], (IssueOpened, ItemState::Unknown));
    assert_eq!(a.posted().len(), 3);

    // The app closed between handing one over and seeing the answer.
    a.edit(|w| w.mood = Mood::Limited);
    a.issue(4, "Four");
    a.tick(34).await;
    sqlx::query("UPDATE update_post_items SET state='sending' WHERE state='queued'")
        .execute(a.core.db.pool())
        .await
        .unwrap();
    a.edit(|w| w.mood = Mood::Fine);
    assert_eq!(a.tick(60).await.messages, 0);
    assert_eq!(a.states(id).await[0], (IssueOpened, ItemState::Unknown));
}

#[tokio::test]
async fn a_deleted_webhook_is_not_used_again_until_the_owner_acts() {
    let a = app().await;
    let id = a.connect(&[IssueOpened]).await;
    a.edit(|w| w.mood = Mood::Gone);
    a.issue(1, "One");
    assert_eq!(a.tick(4).await.errors.len(), 1);
    let before = a.world.lock().unwrap().discord_requests;
    for m in [8, 70, 300] {
        assert_eq!(a.tick(m).await.messages, 0);
    }
    assert_eq!(a.world.lock().unwrap().discord_requests, before);
    let v = a.view(id).await;
    assert_eq!((v.held_by, v.waiting), (Some(HeldBy::Refused), 1));
    assert!(a.posts().test(&a.owner, id).await.is_err());

    // It works again: the test says so, and what waited is posted.
    a.edit(|w| w.mood = Mood::Fine);
    let v = a.posts().test(&a.owner, id).await.unwrap();
    assert_eq!((v.held_by, v.last_error), (None, None));
    assert_eq!(a.tick(304).await.messages, 1);
    let posted = a.posted();
    assert!(posted[0].contains("this is a test") && posted[1].contains("One"));
}

#[tokio::test]
async fn the_emergency_stop_ends_requests_and_quiet_hours_hold_posts() {
    let a = app().await;
    let id = a.connect(&[IssueOpened]).await;
    a.issue(1, "One");
    a.core.set_emergency_stop(true).await.unwrap();
    let count = |a: &App| {
        let w = a.world.lock().unwrap();
        (w.asked.len(), w.discord_requests)
    };
    let before = count(&a);
    assert!(a.tick(4).await.stopped);
    let denied = a.posts().test(&a.owner, id).await.unwrap_err();
    assert!(denied.is_refused_for(aai_core::RefusalCode::EmergencyStop));
    assert_eq!(count(&a), before);
    assert_eq!(a.view(id).await.held_by, Some(HeldBy::EmergencyStop));
    a.core.set_emergency_stop(false).await.unwrap();

    let mut prefs = a.core.notifications.preferences().await.unwrap();
    let t = |m: i64| (a.now + Duration::minutes(m)).time();
    prefs.quiet_hours = Some(aai_comms::QuietHours {
        start: t(-1),
        end: t(60),
        utc_offset_minutes: 0,
    });
    a.core.notifications.set_preferences(&prefs).await.unwrap();
    assert_eq!(a.tick(4).await.messages, 0);
    a.issue(2, "Two");
    assert_eq!(a.tick(8).await.messages, 0);
    let v = a.view(id).await;
    assert_eq!((v.waiting, v.held_by), (2, Some(HeldBy::QuietHours)));
    assert_eq!(a.tick(61).await.messages, 1, "both in one message");
    assert_eq!(a.posted()[0].lines().count(), 2);
}

#[tokio::test]
async fn githubs_rate_limit_holds_the_checks_and_loses_nothing() {
    let a = app().await;
    let id = a.connect(&[IssueOpened]).await;
    a.edit(|w| w.github_limited = true);
    a.issue(1, "One");
    assert_eq!(a.tick(4).await.errors.len(), 1);
    a.edit(|w| w.github_limited = false);
    let asked = a.world.lock().unwrap().asked.len();
    a.tick(12).await;
    assert_eq!(a.world.lock().unwrap().asked.len(), asked);
    assert!(
        a.view(id).await.repositories[0]
            .rate_limited_until
            .is_some()
    );
    assert_eq!(a.tick(40).await.messages, 1);
}

#[tokio::test]
async fn finished_tasks_of_the_chosen_company_are_posted() {
    let a = app().await;
    let other = a
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    let id = a.connect(&[TaskFinished]).await;
    for (n, (company, title)) in [(a.company, "Ship *it*"), (other, "Not yours")]
        .into_iter()
        .enumerate()
    {
        let task = a
            .core
            .tasks
            .create_task(aai_tasks::NewTask::new(company, title))
            .await
            .unwrap();
        sqlx::query("UPDATE tasks SET status='completed', completed_at=? WHERE id=?")
            .bind(aai_storage::ts(a.now + Duration::seconds(30 + n as i64)))
            .bind(task.id.to_string())
            .execute(a.core.db.pool())
            .await
            .unwrap();
    }
    assert_eq!(a.tick(1).await.messages, 1);
    assert_eq!(
        a.posted(),
        vec![r"**Studio**: task finished: Ship \*it\*".to_string()]
    );
    assert_eq!(a.tick(2).await.messages, 0);
    assert_eq!(a.states(id).await, vec![(TaskFinished, ItemState::Posted)]);
}

#[tokio::test]
async fn only_the_owner_connects_and_only_discords_addresses() {
    let a = app().await;
    let try_it = |actor: Actor, input: UpdatePostInput| {
        let posts = a.posts();
        async move { posts.create(&actor, input).await.unwrap_err() }
    };
    let err = try_it(Actor::System, a.input(&[IssueOpened])).await;
    assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
    let evil = UpdatePostInput {
        address: Some(address().replace("discord.com", "evil.example")),
        ..a.input(&[IssueOpened])
    };
    let err = try_it(a.owner.clone(), evil).await;
    assert!(matches!(err, CoreError::Invalid(_)));
    assert!(!err.to_string().contains(&token()));
    for broken in [
        UpdatePostInput {
            events: Default::default(),
            ..a.input(&[IssueOpened])
        },
        UpdatePostInput {
            repositories: vec![],
            ..a.input(&[IssueOpened])
        },
        UpdatePostInput {
            company_id: None,
            ..a.input(&[NeedsYou])
        },
    ] {
        let err = try_it(a.owner.clone(), broken).await;
        assert!(matches!(err, CoreError::Invalid(_)), "{err}");
    }
    a.edit(|w| w.mood = Mood::Gone);
    let err = try_it(a.owner.clone(), a.input(&[IssueOpened])).await;
    assert!(err.to_string().contains("does not know this webhook"));
    a.edit(|w| w.mood = Mood::Fine);
    assert!(a.posts().list().await.unwrap().is_empty());

    let id = a.connect(&[IssueOpened]).await;
    let err = try_it(a.owner.clone(), a.input(&[IssueOpened])).await;
    assert!(matches!(err, CoreError::Conflict(_)), "{err}");

    // Off: nothing is asked, what waited is dropped. On: from then on.
    a.issue(1, "One");
    a.edit(|w| w.mood = Mood::Limited);
    a.tick(4).await;
    let v = a.posts().set_enabled(&a.owner, id, false).await.unwrap();
    assert_eq!(
        (v.waiting, v.recent[0].reason),
        (0, Some(SkipReason::SwitchedOff))
    );
    let asked = a.world.lock().unwrap().asked.len();
    a.edit(|w| w.mood = Mood::Fine);
    a.issue(2, "Two");
    a.tick(8).await;
    assert_eq!(a.world.lock().unwrap().asked.len(), asked);
    a.posts().set_enabled(&a.owner, id, true).await.unwrap();
    assert_eq!(a.tick(12).await.messages, 0);
    a.issue(13 * 60, "Three");
    assert_eq!(a.tick(16).await.messages, 1);
    assert!(a.posted()[0].contains("Three"));
}
