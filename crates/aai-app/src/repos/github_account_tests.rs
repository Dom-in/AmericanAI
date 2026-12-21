//! Connecting GitHub against a local stand-in. github.com is never contacted
//! and the tokens are made up.

use super::*;
use aai_git::RepositoryId;
use aai_git::service::{NewConnectedRepo, RightState};
use aai_security::AuditQuery;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const GOOD: &str = "github_pat_TESTtokenTESTtokenTESTtoken01";
const NEWER: &str = "github_pat_TESTtokenTESTtokenTESTtoken02";
const STRANGER: &str = "github_pat_TESTtokenTESTtokenTESTtoken03";
const REVOKED: &str = "github_pat_TESTtokenTESTtokenTESTtoken04";

fn answer(request: &str) -> (u16, serde_json::Value) {
    let token = request
        .lines()
        .find_map(|l| {
            let (name, value) = l.split_once(": ")?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().trim_start_matches("Bearer "))
        })
        .unwrap_or_default();
    let login = match token {
        GOOD | NEWER => "octo-owner",
        STRANGER => "someone-else",
        _ => return (401, json!({"message": "Bad credentials"})),
    };
    let mut words = request.split_whitespace();
    let (method, path) = (words.next().unwrap(), words.next().unwrap());
    match (method, path.split('?').next().unwrap()) {
        ("GET", "/user") => (200, json!({"login": login, "id": 1})),
        ("GET", "/user/repos") => (
            200,
            json!([{"name": "shop", "full_name": "octo-owner/shop", "owner": {"login": "octo-owner"},
                    "private": true, "permissions": {"push": true}}]),
        ),
        ("GET", "/repos/octo-owner/shop") => (
            200,
            json!({"name": "shop", "full_name": "octo-owner/shop", "owner": {"login": "octo-owner"}}),
        ),
        ("POST", "/repos/octo-owner/shop/git/refs") => {
            (422, json!({"message": "Invalid request."}))
        }
        ("POST", "/repos/octo-owner/shop/pulls") => (
            403,
            json!({"message": "Resource not accessible by personal access token"}),
        ),
        ("GET", "/repos/octo-owner/shop/actions/runs") => (200, json!({"workflow_runs": []})),
        ("GET", "/repos/octo-owner/shop/commits/main/status") => (200, json!({"statuses": []})),
        ("GET", "/repos/octo-owner/shop/issues") => (200, json!([])),
        _ => (404, json!({"message": "Not Found"})),
    }
}

/// One request per connection. Returns the address and the request lines seen.
async fn fake_github() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = String::new();
            let mut buf = [0u8; 4096];
            // Every POST here carries the body `{}`.
            while !(raw.contains("\r\n\r\n") && (raw.starts_with("GET") || raw.ends_with("{}"))) {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
            let line = raw.lines().next().unwrap_or_default().to_string();
            log.lock().unwrap().push(line);
            let (status, body) = answer(&raw);
            let body = body.to_string();
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    (base, seen)
}

struct World {
    core: AppCore,
    owner: Actor,
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
    _dir: tempfile::TempDir,
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let core = AppCore::open_in_memory_at(&dir.path().join("workspaces"))
            .await
            .unwrap();
        let authority = core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let (session, _) = authority.start_unlocked_session().await.unwrap();
        let (base, seen) = fake_github().await;
        Self {
            core,
            owner: session.actor(),
            base,
            seen,
            _dir: dir,
        }
    }

    async fn connect(&self, token: &str, replace: Option<GitAccountId>) -> GithubConnection {
        self.core
            .connect_github_at(&self.owner, token, replace, Some(self.base.clone()))
            .await
            .unwrap()
    }

    async fn connected(&self, token: &str, replace: Option<GitAccountId>) -> GitAccount {
        match self.connect(token, replace).await {
            GithubConnection::Connected { account, .. } => account,
            other => panic!("{other:?}"),
        }
    }

    fn stored(&self, id: GitAccountId) -> Option<String> {
        self.core.git_tokens.get(&aai_git::token_ref(id)).unwrap()
    }

    async fn audit(&self) -> String {
        let page = self
            .core
            .security
            .query_audit(&self.owner, &AuditQuery::default())
            .await
            .unwrap();
        format!("{:?}", page.entries)
    }

    /// Connect a repository that the fake lists, under `account`.
    async fn repository(&self, account: GitAccountId) -> RepositoryId {
        let saved = self
            .core
            .git
            .connect_repository(NewConnectedRepo {
                account_id: Some(account),
                company_id: None,
                project_id: None,
                owner: "octo-owner".into(),
                name: "shop".into(),
                default_branch: Some("main".into()),
                local_path: None,
                pr_mode: Default::default(),
                merge_strategy: Default::default(),
                policy: Default::default(),
                templates: Default::default(),
            })
            .await
            .unwrap();
        saved.id
    }
}

#[tokio::test]
async fn connecting_stores_the_token_once_and_names_the_missing_right() {
    let w = World::new().await;
    let done = w.connect(GOOD, None).await;
    let GithubConnection::Connected {
        account,
        access: Some(access),
    } = &done
    else {
        panic!("{done:?}");
    };
    assert_eq!(account.login.as_deref(), Some("octo-owner"));
    assert_eq!(access.token_kind, Some(TokenKind::FineGrained));
    assert_eq!(access.repositories[0].full_name, "octo-owner/shop");
    let states: Vec<RightState> = access.rights.iter().map(|r| r.state).collect();
    assert_eq!(
        states,
        [
            RightState::Granted,
            RightState::Missing,
            RightState::Granted,
            RightState::Granted,
            RightState::Granted
        ]
    );
    assert_eq!(w.stored(account.id).as_deref(), Some(GOOD));

    let audit = w.audit().await;
    assert!(audit.contains("git.account.connect") && audit.contains("octo-owner"));
    let answer = serde_json::to_string(&done).unwrap();
    for text in [&audit, &answer, &format!("{done:?}")] {
        assert!(!text.contains("TESTtoken"), "{text}");
    }
}

#[tokio::test]
async fn a_refused_token_is_not_kept_and_not_repeated() {
    let w = World::new().await;
    assert_eq!(
        w.connect("my-github-password", None).await,
        GithubConnection::Refused {
            reason: GithubRefusal::NotAToken
        }
    );
    assert!(
        w.seen.lock().unwrap().is_empty(),
        "something that is not a token is never sent"
    );
    assert_eq!(
        w.connect(REVOKED, None).await,
        GithubConnection::Refused {
            reason: GithubRefusal::Rejected
        }
    );
    assert!(w.core.git.list_accounts().await.unwrap().is_empty());
    let audit = w.audit().await;
    assert!(audit.contains("Failed"), "{audit}");
    assert!(!audit.contains("git.account.connect"));
    assert!(!audit.contains("TESTtoken") && !audit.contains("my-github-password"));
}

#[tokio::test]
async fn a_new_token_replaces_the_old_one_only_for_the_same_login() {
    let w = World::new().await;
    let account = w.connected(GOOD, None).await;
    let repo = w.repository(account.id).await;
    assert_eq!(
        w.connect(STRANGER, Some(account.id)).await,
        GithubConnection::Refused {
            reason: GithubRefusal::OtherLogin
        }
    );
    assert_eq!(w.stored(account.id).as_deref(), Some(GOOD));
    let same = w.connected(NEWER, Some(account.id)).await;
    assert_eq!(same.id, account.id);
    assert_eq!(w.stored(account.id).as_deref(), Some(NEWER));
    w.core.git.get_repository(repo).await.unwrap();
    // A second token of the same login (an organisation's) is told apart.
    let second = w.connected(GOOD, None).await;
    assert_eq!(second.display_name, "octo-owner 2");
}

#[tokio::test]
async fn disconnecting_deletes_the_token_and_the_repository_connections() {
    let w = World::new().await;
    let account = w.connected(GOOD, None).await;
    let repo = w.repository(account.id).await;
    w.core
        .disconnect_github(&w.owner, account.id)
        .await
        .unwrap();
    assert_eq!(w.stored(account.id), None);
    assert!(w.core.git.list_accounts().await.unwrap().is_empty());
    assert!(w.core.git.get_repository(repo).await.is_err());
    assert!(w.audit().await.contains("git.account.disconnect"));
    assert!(matches!(
        w.core.disconnect_github(&w.owner, account.id).await,
        Err(CoreError::NotFound { .. })
    ));
}

#[tokio::test]
async fn only_a_signed_in_person_connects_checks_or_disconnects() {
    let w = World::new().await;
    let account = w.connected(GOOD, None).await;
    let asked = w.seen.lock().unwrap().len();
    let employee = Actor::Employee(aai_core::id::EmployeeId::new());
    for actor in [&Actor::System, &employee] {
        let refused = [
            w.core
                .connect_github_at(actor, NEWER, None, Some(w.base.clone()))
                .await
                .map(drop),
            w.core.github_access(actor, account.id).await.map(drop),
            w.core
                .github_saved_access(actor, account.id)
                .await
                .map(drop),
            w.core
                .github_repositories(actor, account.id)
                .await
                .map(drop),
            w.core.disconnect_github(actor, account.id).await,
            w.core.open_github_page(actor, GithubPage::NewToken).await,
        ];
        for r in refused {
            assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
        }
    }
    assert_eq!(w.seen.lock().unwrap().len(), asked, "GitHub was not asked");
    assert_eq!(w.stored(account.id).as_deref(), Some(GOOD));
}

/// Opening the repository window or the account again sends no test request.
#[tokio::test]
async fn the_rights_are_tried_once_and_on_request() {
    let w = World::new().await;
    let posts = || {
        let seen = w.seen.lock().unwrap();
        seen.iter().filter(|l| l.starts_with("POST")).count()
    };
    let GithubConnection::Connected {
        account,
        access: Some(access),
    } = w.connect(GOOD, None).await
    else {
        panic!("not connected");
    };
    let tried = posts();
    assert!(tried > 0);
    let names = w.core.github_repositories(&w.owner, account.id).await;
    assert_eq!(names.unwrap(), vec!["octo-owner/shop"]);
    let saved = w.core.github_saved_access(&w.owner, account.id).await;
    assert_eq!(saved.unwrap().as_ref(), Some(&*access));
    assert_eq!(posts(), tried);
    let again = w.core.github_access(&w.owner, account.id).await.unwrap();
    assert!(posts() > tried && again.checked_at >= access.checked_at);
}
