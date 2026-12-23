//! Connecting Forgejo against a local stand-in on 127.0.0.1. No real
//! instance (codeberg.org or other) is contacted and the tokens are made up.

use super::*;
use crate::automations::github::{GitHubAction, GitHubEvent, GitHubWatchSpec};
use aai_git::RepositoryId;
use aai_git::provider::{NewPullRequest, RepoRef};
use aai_git::service::{NewConnectedRepo, RightState, TokenRight};
use aai_security::AuditQuery;
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const GOOD: &str = "0123456789abcdef0123456789abcdef01234567";
const NEWER: &str = "1123456789abcdef0123456789abcdef01234567";
const STRANGER: &str = "2123456789abcdef0123456789abcdef01234567";
const REVOKED: &str = "3123456789abcdef0123456789abcdef01234567";
const GITHUB_TOKEN: &str = "github_pat_TESTtokenTESTtokenTESTtoken01";

fn user(login: &str) -> serde_json::Value {
    json!({"id": 3, "login": login, "full_name": "", "email": ""})
}

fn shop() -> serde_json::Value {
    json!({"id": 7, "name": "shop", "full_name": "ada/shop", "owner": user("ada"), "private": true,
           "default_branch": "main", "clone_url": "http://127.0.0.1/ada/shop.git",
           "permissions": {"admin": false, "push": true, "pull": true}})
}

/// Forgejo's answers, shaped as in its API reference. The token lacks `write:issue`.
fn answer(request: &str) -> (u16, serde_json::Value) {
    let token = request
        .lines()
        .find_map(|l| {
            let (name, value) = l.split_once(": ")?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().strip_prefix("token ").unwrap_or("-"))
        })
        .unwrap_or_default();
    let login = match token {
        GOOD | NEWER => "ada",
        STRANGER => "someone-else",
        _ => {
            return (
                401,
                json!({"message": "user does not exist [uid: 0, name: ]", "url": ""}),
            );
        }
    };
    let mut words = request.split_whitespace();
    let (method, path) = (words.next().unwrap(), words.next().unwrap());
    let scope = |s: &str| {
        (
            403,
            json!({"message": format!("token does not have at least one of required scope(s): [{s}]"), "url": ""}),
        )
    };
    match (method, path.split('?').next().unwrap()) {
        ("GET", "/api/v1/user") => (200, user(login)),
        ("GET", "/api/v1/user/repos") => (200, json!([shop()])),
        ("GET", "/api/v1/repos/ada/shop") => (200, shop()),
        ("POST", "/api/v1/repos/ada/shop/pulls") if request.ends_with("{}") => (
            422,
            json!([{"fieldNames": ["Head"], "message": "Required"}]),
        ),
        ("POST", "/api/v1/repos/ada/shop/pulls") => (
            201,
            json!({"number": 4, "title": "Fix", "body": "", "state": "open", "user": user("ada"),
                   "head": {"ref": "aai/fix", "sha": "abc"}, "base": {"ref": "main", "sha": "def"},
                   "html_url": "http://127.0.0.1/ada/shop/pulls/4",
                   "created_at": "2026-06-01T00:00:00Z", "updated_at": "2026-06-01T00:00:00Z"}),
        ),
        ("POST", "/api/v1/repos/ada/shop/issues") => scope("write:issue"),
        ("GET", "/api/v1/repos/ada/shop/actions/runs") => {
            (200, json!({"total_count": 0, "workflow_runs": []}))
        }
        ("GET", "/api/v1/repos/ada/shop/commits/main/status") => {
            (200, json!({"state": "", "statuses": []}))
        }
        _ => (
            404,
            json!({"message": "The target couldn't be found.", "url": ""}),
        ),
    }
}

/// One request per connection. Returns the address and the requests seen
/// (request line and Authorization header).
async fn fake_forgejo() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = String::new();
            let mut buf = [0u8; 4096];
            let complete = |raw: &str| {
                let Some((head, body)) = raw.split_once("\r\n\r\n") else {
                    return false;
                };
                let length = head
                    .lines()
                    .find_map(|l| {
                        let (n, v) = l.split_once(": ")?;
                        n.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                body.len() >= length
            };
            while !complete(&raw) {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
            log.lock().unwrap().push(raw.clone());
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
        let (base, seen) = fake_forgejo().await;
        Self {
            core,
            owner: session.actor(),
            base,
            seen,
            _dir: dir,
        }
    }

    async fn connect(&self, token: &str, replace: Option<GitAccountId>) -> ForgejoConnection {
        self.core
            .connect_forgejo(&self.owner, Some(&self.base), token, replace)
            .await
            .unwrap()
    }

    async fn connected(&self, token: &str) -> GitAccount {
        match self.connect(token, None).await {
            ForgejoConnection::Connected { account, .. } => account,
            other => panic!("{other:?}"),
        }
    }

    fn stored(&self, id: GitAccountId) -> Option<String> {
        self.core.git_tokens.get(&aai_git::token_ref(id)).unwrap()
    }

    fn requests(&self) -> usize {
        self.seen.lock().unwrap().len()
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

    async fn repository(&self, account: GitAccountId) -> RepositoryId {
        self.core
            .git
            .connect_repository(NewConnectedRepo {
                account_id: Some(account),
                company_id: None,
                project_id: None,
                owner: "ada".into(),
                name: "shop".into(),
                default_branch: Some("main".into()),
                local_path: None,
                pr_mode: Default::default(),
                merge_strategy: Default::default(),
                policy: Default::default(),
                templates: Default::default(),
            })
            .await
            .unwrap()
            .id
    }
}

#[tokio::test]
async fn connecting_keeps_the_token_for_this_instance_and_names_the_missing_scope() {
    let w = World::new().await;
    let ForgejoConnection::Connected { account, access } = w.connect(GOOD, None).await else {
        panic!("not connected");
    };
    assert_eq!(account.provider, ProviderKind::Forgejo);
    assert_eq!(account.login.as_deref(), Some("ada"));
    assert_eq!(account.base_url, Some(format!("{}/api/v1", w.base)));
    assert_eq!(w.stored(account.id).as_deref(), Some(GOOD));
    let access = access.expect("checked");
    assert_eq!(access.repositories[0].full_name, "ada/shop");
    let state = |right| {
        access
            .rights
            .iter()
            .find(|r| r.right == right)
            .unwrap()
            .state
    };
    assert_eq!(state(TokenRight::Contents), RightState::Granted);
    assert_eq!(state(TokenRight::Issues), RightState::Missing);
    // Every request carried Forgejo's header, to this instance only.
    for raw in w.seen.lock().unwrap().iter() {
        assert!(
            raw.to_ascii_lowercase()
                .contains(&format!("authorization: token {GOOD}"))
        );
    }
    let audit = w.audit().await;
    assert!(audit.contains("forgejo_connect"), "{audit}");
    assert!(
        !audit.contains(GOOD),
        "the token is never in the audit trail"
    );
    assert!(w.core.forgejo_signed_in().await.unwrap());
}

#[tokio::test]
async fn a_github_token_or_a_bad_address_is_never_sent() {
    let w = World::new().await;
    let refused = |c| matches!(c, ForgejoConnection::Refused { .. });
    let reason = |c: ForgejoConnection| match c {
        ForgejoConnection::Refused { reason } => reason,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        reason(w.connect(GITHUB_TOKEN, None).await),
        ForgejoRefusal::NotAToken
    );
    for address in [
        "http://forge.example",
        "ftp://x",
        "https://me:pw@codeberg.org",
        "",
    ] {
        let c = w
            .core
            .connect_forgejo(&w.owner, Some(address), GOOD, None)
            .await
            .unwrap();
        assert!(refused(c.clone()), "{address}");
        assert_eq!(reason(c), ForgejoRefusal::BadAddress);
    }
    assert_eq!(w.requests(), 0, "nothing was sent anywhere");
    assert!(w.core.git.list_accounts().await.unwrap().is_empty());
    assert!(!w.audit().await.contains(GITHUB_TOKEN));
}

#[tokio::test]
async fn a_refused_token_is_not_kept_and_a_replacement_must_be_the_same_login() {
    let w = World::new().await;
    let c = w.connect(REVOKED, None).await;
    assert_eq!(
        c,
        ForgejoConnection::Refused {
            reason: ForgejoRefusal::Rejected
        }
    );
    assert!(w.core.git.list_accounts().await.unwrap().is_empty());

    let account = w.connected(GOOD).await;
    let other = w.connect(STRANGER, Some(account.id)).await;
    assert_eq!(
        other,
        ForgejoConnection::Refused {
            reason: ForgejoRefusal::OtherLogin
        }
    );
    assert_eq!(w.stored(account.id).as_deref(), Some(GOOD));
    // The replacement goes to the account's own instance; no address is needed.
    let replaced = w
        .core
        .connect_forgejo(&w.owner, None, NEWER, Some(account.id))
        .await
        .unwrap();
    assert!(matches!(replaced, ForgejoConnection::Connected { .. }));
    assert_eq!(w.stored(account.id).as_deref(), Some(NEWER));
}

#[tokio::test]
async fn employees_open_pull_requests_through_the_forgejo_account() {
    let w = World::new().await;
    let account = w.connected(GOOD).await;
    let id = w.repository(account.id).await;
    let repo = w.core.git.get_repository(id).await.unwrap();
    let provider = w.core.git.provider(&repo).await.unwrap();
    assert_eq!(provider.kind(), ProviderKind::Forgejo);
    let pr = provider
        .create_pull_request(
            &RepoRef::new("ada", "shop"),
            &NewPullRequest {
                title: "Fix".into(),
                body: String::new(),
                head: "aai/fix".into(),
                base: "main".into(),
                draft: false,
                labels: vec![],
                reviewers: vec![],
            },
        )
        .await
        .unwrap();
    assert_eq!(pr.number, 4);
    // git pushes with a credential scoped to this instance.
    assert!(w.core.git.git_auth(&repo).await.unwrap().is_some());
}

#[tokio::test]
async fn github_only_features_say_so_for_a_forgejo_repository() {
    let w = World::new().await;
    let account = w.connected(GOOD).await;
    let id = w.repository(account.id).await;
    let spec = GitHubWatchSpec {
        name: "New issues".into(),
        company: None,
        repository_id: id,
        event: GitHubEvent::IssueOpened,
        label: None,
        people: vec!["ada".into()],
        action: GitHubAction::Notify,
        max_runs_per_hour: None,
    };
    let asked = w.requests();
    let err = w
        .core
        .github_watch_create(&w.owner, &spec)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("GitHub repositories only"),
        "{err}"
    );
    assert_eq!(
        w.requests(),
        asked,
        "Forgejo was not asked GitHub's questions"
    );
}

#[tokio::test]
async fn only_a_signed_in_person_connects_or_disconnects() {
    let w = World::new().await;
    let account = w.connected(GOOD).await;
    let asked = w.requests();
    let employee = Actor::Employee(aai_core::id::EmployeeId::new());
    for actor in [&Actor::System, &employee] {
        let refused = [
            w.core
                .connect_forgejo(actor, Some(&w.base), NEWER, None)
                .await
                .map(drop),
            w.core.github_access(actor, account.id).await.map(drop),
            w.core.disconnect_github(actor, account.id).await,
            w.core
                .open_forgejo_tokens(
                    actor,
                    ForgejoTokensFor::Account {
                        account_id: account.id,
                    },
                )
                .await,
        ];
        for r in refused {
            assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
        }
    }
    assert_eq!(w.requests(), asked, "Forgejo was not asked");

    w.repository(account.id).await;
    w.core
        .disconnect_github(&w.owner, account.id)
        .await
        .unwrap();
    assert_eq!(w.stored(account.id), None, "the token is deleted");
    assert!(w.core.git.list_repositories().await.unwrap().is_empty());
    assert!(w.audit().await.contains("forgejo_disconnect"));
}

#[test]
fn token_shapes() {
    assert!(looks_like_forgejo_token(GOOD));
    assert!(looks_like_forgejo_token(&format!(" {GOOD}\n")));
    for bad in [
        GITHUB_TOKEN,
        "ghp_0123456789abcdef0123456789abcdef0123",
        "short",
        "a b c d e f g h i j k l m n o p q r s",
    ] {
        assert!(!looks_like_forgejo_token(bad), "{bad}");
    }
}

/// Defence in depth (S241): the form names the provider, the account to
/// replace names its own. When they differ the token is refused before it
/// is sent anywhere, so a GitHub token never reaches a Forgejo server and a
/// Forgejo token never reaches GitHub.
#[tokio::test]
async fn a_token_never_replaces_an_account_of_another_provider() {
    let w = World::new().await;
    let forgejo = w.connected(GOOD).await;
    let before = w.requests();

    // A GitHub token offered for the Forgejo account.
    let err = w
        .core
        .connect_github(&w.owner, GITHUB_TOKEN, Some(forgejo.id))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert!(err.to_string().contains("provider_mismatch"), "{err}");
    assert!(!err.to_string().contains(GITHUB_TOKEN));
    assert_eq!(w.requests(), before, "the Forgejo server saw nothing");
    assert_eq!(w.stored(forgejo.id).as_deref(), Some(GOOD));

    // A Forgejo token offered for a GitHub account. Its address is the
    // stand-in, so a token sent to it would be seen.
    let github = w.connected(NEWER).await;
    aai_storage::sqlx::query("UPDATE git_accounts SET provider = 'github' WHERE id = ?")
        .bind(github.id.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let before = w.requests();
    let err = w
        .core
        .connect_forgejo(&w.owner, None, GOOD, Some(github.id))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalid");
    assert!(err.to_string().contains("provider_mismatch"), "{err}");
    assert_eq!(w.requests(), before, "nothing was sent anywhere");
    assert_eq!(w.stored(github.id).as_deref(), Some(NEWER));
    assert!(!w.audit().await.contains(GOOD));
}
