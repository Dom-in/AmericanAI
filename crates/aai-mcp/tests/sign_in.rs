//! Browser sign-in against a local fake: one axum server plays the MCP
//! server and its sign-in service, and a small "browser" follows the sign-in
//! page. Nothing leaves 127.0.0.1 and no real service was used.

use aai_core::EventBus;
use aai_gateway::{MemorySecretStore, SecretStore};
use aai_mcp::{
    AccessScope, HttpAuth, HttpConfig, McpConfig, McpError, McpManager, McpServerId, McpTransport,
    MemorySecrets, NewMcpServer, OwnClient, SignInRequest, SignInState, TokenRevocation,
};
use aai_oauth::{AnswerPage, OAuthError};
use aai_storage::Db;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Form = HashMap<String, String>;

/// What the fake does differently from a well-behaved service.
#[derive(Clone, Default)]
struct Quirks {
    /// Metadata `issuer` that is not its own.
    false_issuer: bool,
    no_pkce: bool,
    no_registration: bool,
    no_revocation: bool,
    /// `iss` sent back to the browser, when not the real one.
    answer_iss: Option<String>,
    /// The person clicks "Deny".
    deny: bool,
    /// `expires_in` of every access token.
    expires_in: Option<u64>,
    /// Names another resource in its metadata.
    other_resource: bool,
    /// The token address in its metadata.
    token_endpoint: Option<String>,
    /// The sign-in page in its metadata.
    sign_in_page: Option<String>,
    /// 503 at the token address.
    token_outage: bool,
}

#[derive(Default)]
struct World {
    quirks: Quirks,
    base: String,
    /// code -> the authorisation request it answers.
    codes: HashMap<String, Form>,
    valid_access: HashSet<String>,
    valid_refresh: HashSet<String>,
    granted: Vec<String>,
    registrations: Vec<Value>,
    token_requests: Vec<(Option<String>, Form)>,
    revoked: Vec<Form>,
    /// Authorization headers of MCP requests, in order.
    mcp_auth: Vec<Option<String>>,
    /// Answer tool listing with "insufficient scope" unless granted.
    needs_scope: Option<String>,
    counter: u32,
}

type Shared = Arc<Mutex<World>>;

fn form(text: &str) -> Form {
    url::form_urlencoded::parse(text.as_bytes())
        .into_owned()
        .collect()
}

async fn mcp(State(w): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let mut w = w.lock().unwrap();
    let auth = headers
        .get(header::AUTHORIZATION)
        .map(|v| v.to_str().unwrap().to_string());
    w.mcp_auth.push(auth.clone());
    let token = auth.as_deref().and_then(|a| a.strip_prefix("Bearer "));
    let challenge = |status: StatusCode, extra: &str| {
        let value = format!(
            "Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\"{extra}",
            w.base
        );
        (status, [(header::WWW_AUTHENTICATE, value)]).into_response()
    };
    if !token.is_some_and(|t| w.valid_access.contains(t)) {
        return challenge(StatusCode::UNAUTHORIZED, ", scope=\"tools:read\"");
    }
    let method = body["method"].as_str().unwrap_or_default();
    if let Some(scope) = &w.needs_scope
        && method == "tools/list"
        && !w.granted.contains(scope)
    {
        let extra = format!(", error=\"insufficient_scope\", scope=\"{scope}\"");
        return challenge(StatusCode::FORBIDDEN, &extra);
    }
    let result = match method {
        "server/discover" => json!({
            "resultType": "complete", "supportedVersions": ["2026-07-28"],
            "capabilities": {"tools": {}}, "ttlMs": 60000
        }),
        "tools/list" => json!({
            "resultType": "complete", "ttlMs": 60000,
            "tools": [{"name": "read", "description": "Read.", "inputSchema": {"type": "object"}}]
        }),
        _ => {
            return Json(json!({"jsonrpc": "2.0", "id": body["id"],
                "error": {"code": -32601, "message": "no such method"}}))
            .into_response();
        }
    };
    Json(json!({"jsonrpc": "2.0", "id": body["id"], "result": result})).into_response()
}

async fn resource_metadata(State(w): State<Shared>) -> Json<Value> {
    let w = w.lock().unwrap();
    let resource = if w.quirks.other_resource {
        "https://other.example.com/mcp".to_string()
    } else {
        format!("{}/mcp", w.base)
    };
    Json(json!({
        "resource": resource,
        "authorization_servers": [format!("{}/tenant", w.base)],
        "scopes_supported": ["tools:read", "tools:admin"]
    }))
}

async fn service_metadata(State(w): State<Shared>) -> Json<Value> {
    let w = w.lock().unwrap();
    let (b, q) = (&w.base, &w.quirks);
    let mut m = json!({
        "issuer": if q.false_issuer { "https://honest.example".into() } else { format!("{b}/tenant") },
        "authorization_endpoint": q.sign_in_page.clone().unwrap_or(format!("{b}/authorize?theme=dark")),
        "token_endpoint": q.token_endpoint.clone().unwrap_or(format!("{b}/token")),
        "scopes_supported": ["tools:read", "offline_access"],
        "authorization_response_iss_parameter_supported": true,
    });
    if !q.no_pkce {
        m["code_challenge_methods_supported"] = json!(["plain", "S256"]);
    }
    if !q.no_registration {
        m["registration_endpoint"] = json!(format!("{b}/register"));
    }
    if !q.no_revocation {
        m["revocation_endpoint"] = json!(format!("{b}/revoke"));
    }
    Json(m)
}

async fn register(State(w): State<Shared>, Json(body): Json<Value>) -> Response {
    w.lock().unwrap().registrations.push(body);
    (StatusCode::CREATED, Json(json!({"client_id": "client-1"}))).into_response()
}

async fn authorize(State(w): State<Shared>, uri: Uri) -> Response {
    let mut w = w.lock().unwrap();
    let q = form(uri.query().unwrap_or_default());
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["theme"], "dark", "the service's own parameters stay");
    let iss = w
        .quirks
        .answer_iss
        .clone()
        .unwrap_or(format!("{}/tenant", w.base));
    let mut back = url::Url::parse(&q["redirect_uri"]).unwrap();
    if w.quirks.deny {
        back.query_pairs_mut()
            .append_pair("error", "access_denied")
            .append_pair("error_description", "Maybe later");
    } else {
        w.counter += 1;
        let code = format!("code-{}", w.counter);
        back.query_pairs_mut().append_pair("code", &code);
        w.codes.insert(code, q.clone());
    }
    back.query_pairs_mut()
        .append_pair("state", &q["state"])
        .append_pair("iss", &iss);
    (StatusCode::FOUND, [(header::LOCATION, back.to_string())]).into_response()
}

async fn token(State(w): State<Shared>, headers: HeaderMap, body: String) -> Response {
    let mut w = w.lock().unwrap();
    let f = form(&body);
    let auth = headers
        .get(header::AUTHORIZATION)
        .map(|v| v.to_str().unwrap().to_string());
    w.token_requests.push((auth, f.clone()));
    if w.quirks.token_outage {
        return (StatusCode::SERVICE_UNAVAILABLE, "<html>later</html>").into_response();
    }
    let refuse = || {
        let body = json!({"error": "invalid_grant", "error_description": "No longer valid"});
        (StatusCode::BAD_REQUEST, Json(body)).into_response()
    };
    let resource = format!("{}/mcp", w.base);
    if f.get("resource") != Some(&resource) {
        return refuse();
    }
    let scope = match f["grant_type"].as_str() {
        "authorization_code" => {
            let Some(asked) = w.codes.remove(&f["code"]) else {
                return refuse();
            };
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(f["code_verifier"].as_bytes()));
            if asked["code_challenge"] != challenge || asked["redirect_uri"] != f["redirect_uri"] {
                return refuse();
            }
            asked["scope"].clone()
        }
        _ => {
            // Refresh tokens work once.
            if !w.valid_refresh.remove(&f["refresh_token"]) {
                return refuse();
            }
            w.granted.join(" ")
        }
    };
    w.granted = scope.split(' ').map(str::to_string).collect();
    w.counter += 1;
    // Longer than one entry of Windows Credential Manager.
    let access = format!("access-{}-{}", w.counter, "x".repeat(2000));
    let refresh = format!("refresh-{}", w.counter);
    w.valid_access.insert(access.clone());
    w.valid_refresh.insert(refresh.clone());
    let mut answer = json!({
        "access_token": access, "token_type": "bearer",
        "refresh_token": refresh, "scope": scope
    });
    if let Some(seconds) = w.quirks.expires_in {
        answer["expires_in"] = json!(seconds);
    }
    Json(answer).into_response()
}

async fn revoke(State(w): State<Shared>, body: String) -> StatusCode {
    let mut w = w.lock().unwrap();
    let f = form(&body);
    w.valid_access.remove(&f["token"]);
    w.valid_refresh.remove(&f["token"]);
    w.revoked.push(f);
    StatusCode::OK
}

async fn serve(quirks: Quirks) -> Shared {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let world = Arc::new(Mutex::new(World {
        base: format!("http://{}", listener.local_addr().unwrap()),
        quirks,
        ..World::default()
    }));
    let app = Router::new()
        .route("/mcp", post(mcp))
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(resource_metadata),
        )
        // Only the second address in the prescribed order answers.
        .route(
            "/.well-known/openid-configuration/tenant",
            get(service_metadata),
        )
        .route("/register", post(register))
        .route("/authorize", get(authorize))
        .route("/token", post(token))
        .route("/revoke", post(revoke))
        .with_state(world.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    world
}

struct Setup {
    world: Shared,
    db: Db,
    vault: Arc<MemorySecretStore>,
    manager: McpManager,
    id: McpServerId,
}

async fn setup(quirks: Quirks) -> Setup {
    let world = serve(quirks).await;
    let db = Db::open_in_memory().await.unwrap();
    let vault = Arc::new(MemorySecretStore::default());
    let manager = McpManager::new(
        &db,
        EventBus::new(64),
        Arc::new(MemorySecrets::new()),
        McpConfig {
            probe_timeout: Duration::from_secs(5),
            ..McpConfig::default()
        },
    )
    .with_token_store(vault.clone());
    let url = format!("{}/mcp", world.lock().unwrap().base);
    let id = manager
        .add_server(NewMcpServer::new(
            "Remote",
            McpTransport::Http(HttpConfig::new(url)),
            AccessScope::everyone(),
        ))
        .await
        .unwrap()
        .id;
    Setup {
        world,
        db,
        vault,
        manager,
        id,
    }
}

/// Follows the sign-in page and its redirect, like a browser whose owner
/// agrees at once.
fn browser(address: &str) -> Result<(), OAuthError> {
    let address = address.to_string();
    tokio::spawn(async move {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let page = client.get(address).send().await.unwrap();
        let back = page.headers()[header::LOCATION].to_str().unwrap();
        client.get(back).send().await.unwrap();
    });
    Ok(())
}

impl Setup {
    fn request(&self) -> SignInRequest {
        SignInRequest {
            issuer: format!("{}/tenant", self.world.lock().unwrap().base),
            page_host: self.world.lock().unwrap().base.replace("http://", ""),
            own_client: None,
            page: AnswerPage::default(),
            by: "user:owner".into(),
        }
    }

    async fn sign_in(&self) -> Result<aai_mcp::SignInStatus, McpError> {
        self.manager
            .sign_in(self.id, self.request(), &browser)
            .await
    }

    async fn state(&self) -> Option<SignInState> {
        self.manager
            .sign_in_status(self.id)
            .await
            .unwrap()
            .map(|s| s.state)
    }

    fn secret(&self) -> Option<String> {
        self.vault.get(&format!("mcp.oauth.{}", self.id)).unwrap()
    }

    /// Make the stored access token look old without waiting.
    async fn age(&self) {
        sqlx::query("UPDATE mcp_sign_ins SET expires_at = '2020-01-01T00:00:00.000000Z'")
            .execute(self.db.pool())
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn signing_in_gives_the_server_a_token_that_is_stored_only_in_the_vault() {
    let s = setup(Quirks::default()).await;
    // Without a sign-in the server refuses us, and says so.
    assert!(matches!(
        s.manager.connect(s.id).await,
        Err(McpError::Auth { status: 401 })
    ));

    let plan = s.manager.sign_in_plan(s.id).await.unwrap();
    assert_eq!(plan.issuer, s.request().issuer);
    // The challenge decides, not everything the metadata lists.
    assert_eq!(plan.scopes, ["tools:read", "offline_access"]);
    assert!(!plan.needs_own_client);

    let status = s.sign_in().await.unwrap();
    assert_eq!(status.state, SignInState::SignedIn);
    assert_eq!(status.scopes, ["tools:read", "offline_access"]);
    assert!(s.manager.connect(s.id).await.unwrap().connected);

    let server = s.manager.get_server(s.id).await.unwrap();
    let McpTransport::Http(http) = &server.transport else {
        panic!()
    };
    assert_eq!(http.auth, HttpAuth::OAuth);

    let token = {
        let w = s.world.lock().unwrap();
        let r = &w.registrations[0];
        assert_eq!(r["application_type"], "native");
        assert_eq!(r["token_endpoint_auth_method"], "none");
        assert!(
            r["redirect_uris"][0]
                .as_str()
                .unwrap()
                .starts_with("http://127.0.0.1:")
        );
        assert_eq!(w.token_requests[0].1["client_id"], "client-1");
        w.valid_access.iter().next().unwrap().clone()
    };
    assert!(s.secret().is_some());
    // No table holds the token, and no log entry or error does.
    let tables: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'mcp%'")
            .fetch_all(s.db.pool())
            .await
            .unwrap();
    assert!(tables.len() >= 7);
    for (table,) in tables {
        let columns: Vec<(String,)> = sqlx::query_as("SELECT name FROM pragma_table_info(?)")
            .bind(&table)
            .fetch_all(s.db.pool())
            .await
            .unwrap();
        for (column,) in columns {
            let sql = format!("SELECT COUNT(*) FROM {table} WHERE CAST({column} AS TEXT) LIKE ?");
            let hits: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
                .bind(format!("%{}%", &token[..20]))
                .fetch_one(s.db.pool())
                .await
                .unwrap();
            assert_eq!(hits, 0, "{table}.{column}");
        }
    }
    s.manager.shutdown().await;
}

#[tokio::test]
async fn a_dishonest_or_weak_sign_in_service_is_refused_before_the_browser_opens() {
    let cases = [
        (
            Quirks {
                false_issuer: true,
                ..Quirks::default()
            },
            "different name",
        ),
        (
            Quirks {
                no_pkce: true,
                ..Quirks::default()
            },
            "PKCE",
        ),
        (
            Quirks {
                other_resource: true,
                ..Quirks::default()
            },
            "different address",
        ),
        (
            Quirks {
                token_endpoint: Some("http://tokens.example.com/".into()),
                ..Quirks::default()
            },
            "https",
        ),
    ];
    for (quirks, expected) in cases {
        let s = setup(quirks).await;
        let error = s.manager.sign_in_plan(s.id).await.unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        let never = |_: &str| -> Result<(), OAuthError> { panic!("the browser was opened") };
        assert!(s.manager.sign_in(s.id, s.request(), &never).await.is_err());
        assert_eq!(s.state().await, None);
    }
}

#[tokio::test]
async fn a_service_the_owner_was_not_shown_is_refused() {
    let s = setup(Quirks::default()).await;
    let request = SignInRequest {
        issuer: "https://auth.example.com".into(),
        ..s.request()
    };
    let error = s.manager.sign_in(s.id, request, &browser).await;
    assert!(matches!(error, Err(McpError::Conflict(_))));
    assert!(s.world.lock().unwrap().registrations.is_empty());
}

#[tokio::test]
async fn the_owner_is_shown_the_page_of_another_host_and_gets_no_other() {
    let s = setup(Quirks {
        sign_in_page: Some("https://login.example.com:8443/go".into()),
        ..Quirks::default()
    })
    .await;
    let plan = s.manager.sign_in_plan(s.id).await.unwrap();
    assert_eq!(plan.page_host, "login.example.com:8443");
    assert_eq!(plan.issuer, s.request().issuer);
    // The request names the service's own host, as if the page had moved
    // after the owner was asked.
    let never = |_: &str| -> Result<(), OAuthError> { panic!("the browser was opened") };
    let error = s.manager.sign_in(s.id, s.request(), &never).await;
    assert!(matches!(error, Err(McpError::Conflict(_))));
    assert!(s.world.lock().unwrap().registrations.is_empty());
}

#[tokio::test]
async fn a_code_from_another_service_is_never_sent_to_the_token_address() {
    let s = setup(Quirks {
        answer_iss: Some("https://honest.example".into()),
        ..Quirks::default()
    })
    .await;
    let error = s.sign_in().await.unwrap_err();
    assert!(error.to_string().contains("different"), "{error}");
    assert!(s.world.lock().unwrap().token_requests.is_empty());
    assert!(s.secret().is_none());
}

#[tokio::test]
async fn saying_no_in_the_browser_leaves_everything_as_it_was() {
    let s = setup(Quirks {
        deny: true,
        ..Quirks::default()
    })
    .await;
    let error = s.sign_in().await.unwrap_err().to_string();
    assert!(error.contains("access_denied: Maybe later"), "{error}");
    assert_eq!(s.state().await, None);
    let McpTransport::Http(http) = s.manager.get_server(s.id).await.unwrap().transport else {
        panic!()
    };
    assert_eq!(http.auth, HttpAuth::None);
}

#[tokio::test]
async fn waiting_for_the_browser_can_be_cancelled_and_happens_once() {
    let s = setup(Quirks::default()).await;
    let idle = |_: &str| -> Result<(), OAuthError> { Ok(()) };
    let request = s.request();
    let first = s.manager.sign_in(s.id, request, &idle);
    let others = async {
        loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if !s.world.lock().unwrap().registrations.is_empty() {
                break;
            }
        }
        assert!(matches!(s.sign_in().await, Err(McpError::Conflict(_))));
        s.manager.cancel_sign_in(s.id);
    };
    let (result, ()) = tokio::join!(first, others);
    assert!(matches!(result, Err(McpError::Cancelled)));
    // And it can be tried again.
    assert!(s.sign_in().await.is_ok());
}

#[tokio::test]
async fn tokens_for_a_server_that_changed_meanwhile_are_withdrawn_and_not_kept() {
    let s = setup(Quirks::default()).await;
    let (tell, mut address) = tokio::sync::mpsc::unbounded_channel();
    let open = move |a: &str| -> Result<(), OAuthError> {
        tell.send(a.to_string()).unwrap();
        Ok(())
    };
    let sign_in = s.manager.sign_in(s.id, s.request(), &open);
    let owner = async {
        let address = address.recv().await.unwrap();
        let elsewhere = format!("{}/other", s.world.lock().unwrap().base);
        let patch = aai_mcp::McpServerPatch {
            transport: Some(McpTransport::Http(HttpConfig::new(elsewhere))),
            ..Default::default()
        };
        s.manager.update_server(s.id, patch).await.unwrap();
        browser(&address).unwrap();
    };
    let (result, ()) = tokio::join!(sign_in, owner);
    assert!(matches!(result, Err(McpError::Conflict(_))), "{result:?}");
    assert!(s.secret().is_none());
    assert!(s.state().await.is_none());
    assert_eq!(s.world.lock().unwrap().revoked.len(), 2);
}

#[tokio::test]
async fn tokens_are_renewed_when_old_and_when_refused() {
    let s = setup(Quirks {
        expires_in: Some(3600),
        ..Quirks::default()
    })
    .await;
    s.sign_in().await.unwrap();
    s.manager.connect(s.id).await.unwrap();

    // Old: renewed before the request, so the server never refuses.
    s.age().await;
    let seen = s.world.lock().unwrap().mcp_auth.len();
    s.manager.refresh_tools(s.id).await.unwrap();
    {
        let w = s.world.lock().unwrap();
        assert!(w.mcp_auth[seen..].iter().all(|a| {
            let token = a.as_deref().unwrap().strip_prefix("Bearer ").unwrap();
            w.valid_access.contains(token)
        }));
        assert_eq!(
            w.token_requests.last().unwrap().1["grant_type"],
            "refresh_token"
        );
    }

    // Refused although not old: renewed once and tried again.
    s.world.lock().unwrap().valid_access.clear();
    s.manager.refresh_tools(s.id).await.unwrap();
    assert_eq!(s.state().await, Some(SignInState::SignedIn));
    assert_eq!(s.world.lock().unwrap().token_requests.len(), 3);
}

#[tokio::test]
async fn many_requests_at_once_renew_only_once() {
    let s = setup(Quirks {
        expires_in: Some(3600),
        ..Quirks::default()
    })
    .await;
    s.sign_in().await.unwrap();
    s.manager.connect(s.id).await.unwrap();
    s.age().await;
    let calls = (0..8).map(|_| s.manager.refresh_tools(s.id));
    for result in futures::future::join_all(calls).await {
        result.unwrap();
    }
    assert_eq!(s.world.lock().unwrap().token_requests.len(), 2);
}

#[tokio::test]
async fn an_outage_keeps_the_sign_in_and_a_refusal_ends_it() {
    let s = setup(Quirks::default()).await;
    s.sign_in().await.unwrap();
    {
        let mut w = s.world.lock().unwrap();
        w.valid_access.clear();
        w.quirks.token_outage = true;
    }
    let error = s.manager.connect(s.id).await.unwrap_err();
    assert!(matches!(error, McpError::SignIn(_)), "{error:?}");
    assert_eq!(s.state().await, Some(SignInState::SignedIn));
    assert!(s.secret().is_some());

    {
        let mut w = s.world.lock().unwrap();
        w.quirks.token_outage = false;
        w.valid_refresh.clear();
    }
    // The owner's own retry is not held back by the earlier failure for long.
    let mut result = s.manager.connect(s.id).await;
    while let Err(McpError::Backoff { retry_after }) = result {
        tokio::time::sleep(retry_after).await;
        result = s.manager.connect(s.id).await;
    }
    assert!(matches!(result, Err(McpError::SignInNeeded)), "{result:?}");
    assert_eq!(s.state().await, Some(SignInState::Ended));
    assert!(s.secret().is_none());

    s.sign_in().await.unwrap();
    assert!(s.manager.connect(s.id).await.unwrap().connected);
}

#[tokio::test]
async fn a_request_for_more_access_is_shown_and_the_next_sign_in_asks_for_it() {
    let s = setup(Quirks::default()).await;
    s.world.lock().unwrap().needs_scope = Some("tools:write".into());
    s.sign_in().await.unwrap();
    assert!(matches!(
        s.manager.connect(s.id).await,
        Err(McpError::Auth { status: 403 })
    ));
    assert_eq!(s.state().await, Some(SignInState::NeedsMoreAccess));
    let plan = s.manager.sign_in_plan(s.id).await.unwrap();
    assert_eq!(plan.scopes, ["tools:read", "offline_access", "tools:write"]);
    s.sign_in().await.unwrap();
    assert_eq!(s.state().await, Some(SignInState::SignedIn));
    assert!(s.manager.connect(s.id).await.unwrap().connected);
}

#[tokio::test]
async fn signing_out_withdraws_the_tokens_and_deletes_them() {
    let s = setup(Quirks::default()).await;
    s.sign_in().await.unwrap();
    let report = s.manager.sign_out(s.id).await.unwrap().unwrap();
    assert_eq!(report.revocation, TokenRevocation::Revoked);
    {
        let w = s.world.lock().unwrap();
        let hints: Vec<&str> = w
            .revoked
            .iter()
            .map(|f| f["token_type_hint"].as_str())
            .collect();
        assert_eq!(hints, ["refresh_token", "access_token"]);
        assert!(w.valid_access.is_empty() && w.valid_refresh.is_empty());
    }
    assert!(s.secret().is_none());
    assert_eq!(s.state().await, None);
    assert!(s.manager.sign_out(s.id).await.unwrap().is_none());

    let s = setup(Quirks {
        no_revocation: true,
        ..Quirks::default()
    })
    .await;
    s.sign_in().await.unwrap();
    let report = s.manager.sign_out(s.id).await.unwrap().unwrap();
    assert_eq!(report.revocation, TokenRevocation::NotOffered);
    assert!(s.secret().is_none());
}

#[tokio::test]
async fn removing_the_server_signs_out_first() {
    let s = setup(Quirks::default()).await;
    s.sign_in().await.unwrap();
    s.manager.remove_server(s.id).await.unwrap();
    assert_eq!(s.world.lock().unwrap().revoked.len(), 2);
    assert!(s.secret().is_none());
}

#[tokio::test]
async fn a_token_never_follows_the_server_to_another_address() {
    let s = setup(Quirks::default()).await;
    s.sign_in().await.unwrap();
    let elsewhere = serve(Quirks::default()).await;
    let mut config = HttpConfig::new(format!("{}/mcp", elsewhere.lock().unwrap().base));
    config.auth = HttpAuth::OAuth;
    let patch = aai_mcp::McpServerPatch {
        transport: Some(McpTransport::Http(config)),
        ..Default::default()
    };
    s.manager.update_server(s.id, patch).await.unwrap();
    assert!(matches!(
        s.manager.connect(s.id).await,
        Err(McpError::SignInNeeded)
    ));
    assert!(elsewhere.lock().unwrap().mcp_auth.is_empty());
}

#[tokio::test]
async fn an_app_the_owner_registered_is_used_where_apps_cannot_register() {
    let s = setup(Quirks {
        no_registration: true,
        ..Quirks::default()
    })
    .await;
    let plan = s.manager.sign_in_plan(s.id).await.unwrap();
    assert!(plan.needs_own_client);
    assert!(matches!(s.sign_in().await, Err(McpError::Invalid(_))));
    let request = SignInRequest {
        own_client: Some(OwnClient {
            id: "my app".into(),
            secret: Some("p@ss:word".into()),
        }),
        ..s.request()
    };
    assert!(!format!("{request:?}").contains("p@ss"));
    s.manager.sign_in(s.id, request, &browser).await.unwrap();
    let w = s.world.lock().unwrap();
    let (auth, form) = &w.token_requests[0];
    assert_eq!(form["redirect_uri"], plan.own_client_redirect_uri);
    assert!(!form.contains_key("client_secret"));
    let basic = auth.as_deref().unwrap().strip_prefix("Basic ").unwrap();
    assert_eq!(
        String::from_utf8(STANDARD.decode(basic).unwrap()).unwrap(),
        "my+app:p%40ss%3Aword"
    );
}
