//! A stand-in for OpenAI's sign-in and Responses servers, with a real RSA
//! key so the ID token check is the one that ships.

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::signature::{KeyPair as _, RSA_PKCS1_SHA256};
use axum::extract::{RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

const ALL_SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";

fn key() -> &'static KeyPair {
    static KEY: OnceLock<KeyPair> = OnceLock::new();
    KEY.get_or_init(|| KeyPair::generate(KeySize::Rsa2048).unwrap())
}

/// One DER element: (content, rest).
fn der(b: &[u8]) -> (&[u8], &[u8]) {
    let (len, start) = match b[1] {
        n if n < 0x80 => (n as usize, 2),
        n => {
            let k = (n & 0x7f) as usize;
            let len = b[2..2 + k]
                .iter()
                .fold(0, |a, x| (a << 8) | usize::from(*x));
            (len, 2 + k)
        }
    };
    (&b[start..start + len], &b[start + len..])
}

fn jwks() -> Value {
    // PKCS#1: SEQUENCE { modulus INTEGER, exponent INTEGER }
    let (seq, _) = der(key().public_key().as_ref());
    let (n, rest) = der(seq);
    let (e, _) = der(rest);
    let n = n.strip_prefix(&[0]).unwrap_or(n);
    let b64 = |b: &[u8]| URL_SAFE_NO_PAD.encode(b);
    json!({"keys": [{
        "kty": "RSA", "use": "sig", "kid": "k1", "alg": "RS256", "n": b64(n), "e": b64(e),
    }]})
}

fn sign(header: &Value, claims: &Value) -> String {
    let b64 = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
    let text = format!("{}.{}", b64(header), b64(claims));
    let mut sig = vec![0; key().public_modulus_len()];
    key()
        .sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            text.as_bytes(),
            &mut sig,
        )
        .unwrap();
    format!("{text}.{}", URL_SAFE_NO_PAD.encode(sig))
}

struct Inner {
    base: String,
    person: String,
    scopes: String,
    lifetime: i64,
    decline_next: bool,
    tamper: Option<String>,
    refuse_refresh: Option<(u16, String)>,
    fail_next: Option<(u16, Value)>,
    /// Every request about models or answers is refused with this.
    refuse_all: Option<(u16, Value)>,
    asked: usize,
    authorize: Vec<String>,
    token: Vec<Value>,
    revoked: Vec<Value>,
    responses: Vec<Value>,
    /// The refresh token that is valid now; each works once.
    refresh: String,
    issued: u32,
}

#[derive(Clone)]
pub struct Fake {
    pub base: String,
    inner: Arc<Mutex<Inner>>,
}

type S = State<Arc<Mutex<Inner>>>;

pub fn query(q: &str, key: &str) -> Option<String> {
    reqwest::Url::parse(&format!("http://x/?{q}"))
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn form(body: &str) -> Value {
    let pairs: HashMap<String, String> = reqwest::Url::parse(&format!("http://x/?{body}"))
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    json!(pairs)
}

async fn authorize(State(s): S, RawQuery(q): RawQuery) -> Redirect {
    let q = q.unwrap();
    let mut s = s.lock().unwrap();
    s.authorize.push(q.clone());
    let mut back = reqwest::Url::parse(&query(&q, "redirect_uri").unwrap()).unwrap();
    {
        let mut b = back.query_pairs_mut();
        b.append_pair("state", &query(&q, "state").unwrap());
        b.append_pair("iss", &s.base);
        if std::mem::take(&mut s.decline_next) {
            b.append_pair("error", "access_denied");
        } else {
            b.append_pair("code", "code-1");
            if query(&q, "client_id").as_deref() == Some("dynamic_agent_client") {
                b.append_pair("client_id", "oaiapp_1");
            }
        }
    }
    Redirect::to(back.as_str())
}

fn refused(status: u16, code: &str) -> Response {
    let status = StatusCode::from_u16(status).unwrap();
    (status, Json(json!({"error": code}))).into_response()
}

async fn token(State(s): S, body: String) -> Response {
    let f = form(&body);
    let mut s = s.lock().unwrap();
    s.token.push(f.clone());
    let refreshing = f["grant_type"] == "refresh_token";
    if refreshing {
        if let Some((status, code)) = s.refuse_refresh.take() {
            return refused(status, &code);
        }
        if f["refresh_token"] != s.refresh.as_str() {
            return refused(400, "refresh_token_reused");
        }
    } else {
        let asked = s.authorize.last().unwrap().clone();
        let verifier = f["code_verifier"].as_str().unwrap();
        let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, verifier.as_bytes());
        let challenge = URL_SAFE_NO_PAD.encode(digest);
        if query(&asked, "code_challenge") != Some(challenge)
            || query(&asked, "redirect_uri").as_deref() != f["redirect_uri"].as_str()
            || f["code"] != "code-1"
            || f["client_id"] != "oaiapp_1"
        {
            return refused(400, "invalid_grant");
        }
    }
    s.issued += 1;
    s.refresh = format!("refresh-{}", s.issued);
    let mut answer = json!({
        // Long like a real one, to go through the split storage.
        "access_token": format!("access-{}-{}", s.issued, "x".repeat(3000)),
        "refresh_token": s.refresh, "token_type": "Bearer",
        "expires_in": s.lifetime, "scope": s.scopes,
    });
    if !refreshing {
        let nonce = query(s.authorize.last().unwrap(), "nonce").unwrap();
        answer["id_token"] = json!(id_token(&s, &nonce));
    }
    Json(answer).into_response()
}

fn id_token(s: &Inner, nonce: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut header = json!({"alg": "RS256", "kid": "k1", "typ": "JWT"});
    let mut claims = json!({
        "iss": s.base, "aud": "oaiapp_1", "sub": format!("user-{}", s.person),
        "email": format!("{}@example.com", s.person), "nonce": nonce,
        "iat": now, "exp": now + 600,
    });
    match s.tamper.as_deref() {
        Some("nonce") => claims["nonce"] = json!("other"),
        Some("aud") => claims["aud"] = json!("oaiapp_other"),
        Some("iss") => claims["iss"] = json!("https://evil.example"),
        Some("exp") => claims["exp"] = json!(now - 3600),
        Some("alg") => header["alg"] = json!("none"),
        _ => {}
    }
    let mut t = sign(&header, &claims);
    if s.tamper.as_deref() == Some("signature") {
        let (head, _) = t.rsplit_once('.').unwrap();
        t = format!("{head}.{}", URL_SAFE_NO_PAD.encode([7u8; 256]));
    }
    t
}

async fn revoke(State(s): S, body: String) -> StatusCode {
    s.lock().unwrap().revoked.push(form(&body));
    StatusCode::OK
}

/// The refusal set with [`Fake::refuse_all`]; counts the request.
fn refusal(s: &mut Inner) -> Option<Response> {
    s.asked += 1;
    let (status, body) = s.refuse_all.clone()?;
    Some((StatusCode::from_u16(status).unwrap(), Json(body)).into_response())
}

async fn models(State(s): S) -> Response {
    if let Some(r) = refusal(&mut s.lock().unwrap()) {
        return r;
    }
    Json(json!({"models": [
        {"slug": "gpt-a", "display_name": "GPT A", "visibility": "list"},
        {"slug": "gpt-x", "display_name": "Internal", "visibility": "hide"},
    ]}))
    .into_response()
}

async fn responses(State(s): S, Json(body): Json<Value>) -> Response {
    let mut s = s.lock().unwrap();
    if let Some(r) = refusal(&mut s) {
        return r;
    }
    if let Some((status, b)) = s.fail_next.take() {
        return (StatusCode::from_u16(status).unwrap(), Json(b)).into_response();
    }
    s.responses.push(body);
    let events = [
        json!({"type": "response.created", "response": {}}),
        json!({"type": "response.output_text.delta", "delta": "Hello "}),
        json!({"type": "response.output_text.delta", "delta": "world"}),
        json!({"type": "response.completed", "response": {
            "model": "gpt-a",
            "output": [{"type": "message", "content": [
                {"type": "output_text", "text": "Hello world"}]}],
            "usage": {"input_tokens": 5, "output_tokens": 2}}}),
    ];
    let text: String = events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect();
    ([("content-type", "text/event-stream")], text).into_response()
}

impl Fake {
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let inner = Arc::new(Mutex::new(Inner {
            base: base.clone(),
            person: "one".into(),
            scopes: ALL_SCOPES.into(),
            lifetime: 3600,
            decline_next: false,
            tamper: None,
            refuse_refresh: None,
            fail_next: None,
            refuse_all: None,
            asked: 0,
            authorize: vec![],
            token: vec![],
            revoked: vec![],
            responses: vec![],
            refresh: String::new(),
            issued: 0,
        }));
        let router = Router::new()
            .route("/api/accounts/authorize", get(authorize))
            .route("/api/accounts/oauth/token", post(token))
            .route("/api/accounts/oauth/revoke", post(revoke))
            .route("/.well-known/jwks.json", get(|| async { Json(jwks()) }))
            .route("/v1/models", get(models))
            .route("/v1/responses", post(responses))
            .with_state(inner.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { base, inner }
    }

    fn set(&self, f: impl FnOnce(&mut Inner)) {
        f(&mut self.inner.lock().unwrap());
    }

    pub fn person(&self, name: &str) {
        self.set(|s| s.person = name.into());
    }

    pub fn grant_scopes(&self, scopes: &str) {
        self.set(|s| s.scopes = scopes.into());
    }

    pub fn grant_all_scopes(&self) {
        self.grant_scopes(ALL_SCOPES);
    }

    pub fn token_lifetime(&self, secs: i64) {
        self.set(|s| s.lifetime = secs);
    }

    pub fn decline(&self) {
        self.set(|s| s.decline_next = true);
    }

    pub fn tamper(&self, what: &str) {
        self.set(|s| s.tamper = Some(what.into()));
    }

    pub fn refuse_refresh(&self, status: u16, code: &str) {
        self.set(|s| s.refuse_refresh = Some((status, code.into())));
    }

    pub fn fail_next(&self, status: u16, body: Value) {
        self.set(|s| s.fail_next = Some((status, body)));
    }

    /// What an account OpenAI does not accept gets, at every request.
    pub fn refuse_all(&self, status: u16, body: Value) {
        self.set(|s| s.refuse_all = Some((status, body)));
    }

    /// How many requests for models or answers arrived.
    pub fn asked(&self) -> usize {
        self.inner.lock().unwrap().asked
    }

    pub fn authorize_requests(&self) -> Vec<String> {
        self.inner.lock().unwrap().authorize.clone()
    }

    pub fn responses_bodies(&self) -> Vec<Value> {
        self.inner.lock().unwrap().responses.clone()
    }

    pub fn revoked(&self) -> Vec<Value> {
        self.inner.lock().unwrap().revoked.clone()
    }

    pub fn grants(&self, kind: &str) -> Vec<Value> {
        let all = self.inner.lock().unwrap().token.clone();
        all.into_iter()
            .filter(|f| f["grant_type"] == kind)
            .collect()
    }
}
