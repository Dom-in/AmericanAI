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

mod with_the_tools {
    //! The account and the Marketplace app are one connection.
    use super::*;
    use crate::extensions::apps::{AppConnectionView, AppScope, ConnectAppInput, GithubUse};
    use aai_org::{NewCompany, NewEmployee, RoleKind};
    use std::collections::BTreeMap;

    impl World {
        /// The account's address: the stand-in, or `None` as for github.com.
        /// Nothing is sent while it is `None`.
        async fn address(&self, id: GitAccountId, base: Option<&str>) {
            aai_storage::sqlx::query("UPDATE git_accounts SET base_url = ? WHERE id = ?")
                .bind(base)
                .bind(id.to_string())
                .execute(self.core.db.pool())
                .await
                .unwrap();
        }

        async fn input(&self) -> ConnectAppInput {
            let company = NewCompany::named("Acme");
            let company_id = self.core.org.create_company(company).await.unwrap().id;
            ConnectAppInput {
                app_id: GITHUB_APP.into(),
                scope: AppScope::Company { company_id },
                git_account: None,
                values: BTreeMap::new(),
            }
        }

        async fn tools(&self, account: GitAccountId) -> AppConnectionView {
            let mut input = self.input().await;
            input.git_account = Some(account);
            self.address(account, None).await;
            let view = self.core.app_connect(&self.owner, input).await.unwrap();
            self.address(account, Some(&self.base)).await;
            view
        }

        async fn tools_token(&self, view: &AppConnectionView) -> Option<String> {
            let server = self.core.mcp.get_server(view.server_id).await.unwrap();
            let refs = server.transport.secret_refs();
            assert_eq!(refs.len(), 1);
            self.core.secrets.get(refs[0].as_str()).unwrap()
        }

        async fn card(&self) -> crate::extensions::apps::AppCard {
            let apps = self.core.apps().await.unwrap().apps;
            apps.into_iter().find(|a| a.app.id == GITHUB_APP).unwrap()
        }
    }

    #[tokio::test]
    async fn the_tools_use_the_accounts_token_and_follow_it() {
        let w = World::new().await;
        assert!(!w.card().await.signed_in);
        let account = w.connected(GOOD, None).await;
        let card = w.card().await;
        assert!(card.signed_in && card.connection.is_none());

        let view = w.tools(account.id).await;
        assert_eq!(view.git_account, Some(account.id));
        assert!(!view.open_to_employees, "connecting gives nobody access");
        assert_eq!(w.tools_token(&view).await.as_deref(), Some(GOOD));

        w.connected(NEWER, Some(account.id)).await;
        assert_eq!(w.tools_token(&view).await.as_deref(), Some(NEWER));
        assert!(!w.audit().await.contains("TESTtoken"));
    }

    #[tokio::test]
    async fn disconnecting_says_what_stops_and_leaves_employees_and_folders() {
        let w = World::new().await;
        let account = w.connected(GOOD, None).await;
        let repo = w.repository(account.id).await;
        let folder = w._dir.path().join("shop");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("notes.txt"), "mine").unwrap();
        let mut saved = w.core.git.get_repository(repo).await.unwrap();
        saved.local_path = Some(folder.clone());
        w.core.git.update_repository(&saved).await.unwrap();
        let view = w.tools(account.id).await;
        let AppScope::Company { company_id } = view.scope else {
            panic!("connected for a company")
        };
        let ada = NewEmployee::new(company_id, "Ada", "Writer", RoleKind::Specialist);
        let ada = w.core.org.hire_employee(ada).await.unwrap();

        let used = w.core.github_account_use(&w.owner, account.id).await;
        let used = used.unwrap();
        assert_eq!(used.repositories[0].full_name, "octo-owner/shop");
        assert_eq!(used.repositories[0].folder.as_ref(), Some(&folder));
        assert!(used.employee_tools);

        let disconnected = w.core.disconnect_github(&w.owner, account.id).await;
        disconnected.unwrap();
        let card = w.card().await;
        assert!(!card.signed_in && card.connection.is_none());
        assert!(w.core.mcp.get_server(view.server_id).await.is_err());
        assert_eq!(w.stored(account.id), None);
        assert_eq!(
            std::fs::read_to_string(folder.join("notes.txt")).unwrap(),
            "mine"
        );
        let after = w.core.org.get_employee(ada.id).await.unwrap();
        assert_eq!(after.status, ada.status);
    }

    #[tokio::test]
    async fn tools_with_their_own_token_stay_until_the_owner_joins_them() {
        let w = World::new().await;
        let mut input = w.input().await;
        input.values.insert("token".into(), NEWER.into());
        let own = w.core.app_connect(&w.owner, input).await.unwrap();
        assert_eq!(own.git_account, None);

        // Another account comes and goes: these tools are not touched.
        let first = w.connected(GOOD, None).await;
        w.core.disconnect_github(&w.owner, first.id).await.unwrap();
        assert_eq!(w.tools_token(&own).await.as_deref(), Some(NEWER));

        let account = w.connected(GOOD, None).await;
        w.address(account.id, None).await;
        let joined = w.core.github_tools_use_account(&w.owner, account.id).await;
        let joined = joined.unwrap();
        assert_eq!(joined.server_id, own.server_id, "what was reviewed stays");
        assert_eq!(joined.git_account, Some(account.id));
        assert_eq!(w.tools_token(&joined).await.as_deref(), Some(GOOD));
    }

    #[tokio::test]
    async fn a_token_is_shared_only_by_a_person_and_only_with_github() {
        let w = World::new().await;
        let account = w.connected(GOOD, None).await;
        let mut input = w.input().await;
        input.git_account = Some(account.id);
        // Another server's token (here the stand-in's) never goes to GitHub's tools.
        assert!(w.core.app_connect(&w.owner, input.clone()).await.is_err());
        w.address(account.id, None).await;
        let mut other_app = input.clone();
        other_app.app_id = "linear".into();
        assert!(w.core.app_connect(&w.owner, other_app).await.is_err());
        for actor in [
            Actor::System,
            Actor::Employee(aai_core::id::EmployeeId::new()),
        ] {
            let refused = [
                w.core.app_connect(&actor, input.clone()).await.map(drop),
                w.core
                    .github_tools_use_account(&actor, account.id)
                    .await
                    .map(drop),
                w.core
                    .github_account_use(&actor, account.id)
                    .await
                    .map(drop),
            ];
            for r in refused {
                assert!(matches!(r, Err(CoreError::PermissionDenied(_))), "{r:?}");
            }
        }
        assert!(w.core.mcp.list_servers().await.unwrap().is_empty());
        let nothing = w.core.github_account_use(&w.owner, account.id).await;
        assert_eq!(nothing.unwrap(), GithubUse::default());
    }
}
