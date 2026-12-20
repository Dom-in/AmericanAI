//! A loopback stand-in for Discord: the few HTTP endpoints the bot uses and
//! a Gateway. discord.com and discord.gg are never contacted, and the token
//! is made up. Shared with aai-app's tests.
#![allow(dead_code)]

use axum::Router;
use axum::extract::{Json, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;

/// Not a real token: only its shape is.
pub const TOKEN: &str = "FAKEFAKEFAKEFAKEFAKEFAKE01.FakeXx.not_a_real_token_only_for_tests_0000000";
pub const APP: &str = "1300000000000000100";
pub const BOT: &str = "1300000000000000101";
pub const OWNER: &str = "1300000000000000201";
pub const OWNER_DM: &str = "1300000000000000202";
pub const FRIEND: &str = "1300000000000000301";
pub const FRIEND_DM: &str = "1300000000000000302";
pub const STRANGER: &str = "1300000000000000401";
pub const STRANGER_DM: &str = "1300000000000000402";
pub const GUILD: &str = "1300000000000000500";
pub const ROOM: &str = "1300000000000000501";
pub const OTHER_ROOM: &str = "1300000000000000502";

pub enum Push {
    /// Sent as it is.
    Raw(Value),
    Close(u16),
    /// The connection ends without a word.
    Drop,
}

#[derive(Default)]
pub struct Inner {
    pub identifies: Vec<Value>,
    pub resumes: Vec<Value>,
    pub heartbeats: Vec<Value>,
    pub posts: Vec<(String, Value)>,
    pub requests: Vec<String>,
    pub headers: Vec<HeaderMap>,
    /// Answers to the next posts, instead of taking them.
    pub refuse_posts: Vec<(u16, Value)>,
    pub starts_left: u64,
    pub interval_ms: u64,
    pub no_acks: bool,
    /// Where READY says to resume; the stand-in itself when empty.
    pub resume_at: Option<String>,
    pub gateway_url: String,
    pub connections: usize,
    /// Close codes the bot sent.
    pub closed: Vec<Option<u16>>,
    live: Option<mpsc::UnboundedSender<Push>>,
    seq: i64,
    next_id: i64,
}

#[derive(Clone)]
pub struct Fake {
    pub inner: Arc<Mutex<Inner>>,
    pub port: u16,
}

/// An id made at `millis`, as Discord makes them.
pub fn id_at(millis: i64, n: i64) -> String {
    (((millis - 1_420_070_400_000) << 22) | (n & 0x3f_ffff)).to_string()
}

impl Fake {
    pub async fn serve() -> Self {
        let gateway = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let gateway_url = format!("ws://{}", gateway.local_addr().unwrap());
        let api = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = api.local_addr().unwrap().port();
        let fake = Self {
            inner: Arc::new(Mutex::new(Inner {
                starts_left: 1000,
                interval_ms: 40_000,
                gateway_url,
                ..Inner::default()
            })),
            port,
        };
        let app = Router::new()
            .route("/api/v10/users/@me", get(me))
            .route("/api/v10/applications/@me", get(application))
            .route("/api/v10/gateway/bot", get(gateway_bot))
            .route("/api/v10/channels/{id}", get(channel))
            .route("/api/v10/channels/{id}/messages", post(message))
            .with_state(fake.clone());
        tokio::spawn(async move { axum::serve(api, app).await.unwrap() });
        let f = fake.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = gateway.accept().await {
                tokio::spawn(socket(f.clone(), stream));
            }
        });
        fake
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    pub fn push(&self, p: Push) {
        let live = self.lock().live.clone();
        live.expect("the bot is connected").send(p).ok();
    }

    /// An event with the next sequence number.
    pub fn event(&self, name: &str, d: Value) {
        let seq = {
            let mut s = self.lock();
            s.seq += 1;
            s.seq
        };
        self.push(Push::Raw(json!({ "op": 0, "t": name, "s": seq, "d": d })));
    }

    /// A message typed by a person now (`millis`). Returns its payload.
    pub fn message(
        &self,
        millis: i64,
        author: &str,
        channel: &str,
        guild: Option<&str>,
        text: &str,
    ) -> Value {
        let n = {
            let mut s = self.lock();
            s.next_id += 1;
            s.next_id
        };
        let mut m = json!({
            "id": id_at(millis, n),
            "channel_id": channel,
            "author": { "id": author, "username": "dom", "bot": false },
            "type": 0,
            "content": text,
            "mentions": [],
        });
        if let Some(g) = guild {
            m["guild_id"] = json!(g);
        }
        m
    }

    pub fn say(&self, millis: i64, author: &str, channel: &str, guild: Option<&str>, text: &str) {
        let m = self.message(millis, author, channel, guild, text);
        self.event("MESSAGE_CREATE", m);
    }

    /// Texts posted to `channel`.
    pub fn posted(&self, channel: &str) -> Vec<String> {
        let s = self.lock();
        let of = |(c, b): &(String, Value)| {
            (c == channel).then(|| b["content"].as_str().unwrap().to_string())
        };
        s.posts.iter().filter_map(of).collect()
    }

    pub async fn until(&self, what: &str, ready: impl Fn(&Inner) -> bool) {
        for _ in 0..1500 {
            if ready(&self.lock()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it did not happen: {what}");
    }

    /// Wait for a post to `channel` that contains `text`.
    pub async fn until_posted(&self, channel: &str, text: &str) {
        let has = |s: &Inner| {
            s.posts
                .iter()
                .any(|(c, b)| c == channel && b["content"].as_str().unwrap().contains(text))
        };
        for _ in 0..2000 {
            if has(&self.lock()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no {text:?} in {channel}: {:#?}", self.lock().posts);
    }

    pub async fn until_online(&self) {
        self.until("the bot connects", |s| s.live.is_some()).await;
    }
}

type Answer = (StatusCode, Json<Value>);

fn seen(fake: &Fake, what: String, headers: &HeaderMap) -> Option<Answer> {
    let mut s = fake.lock();
    s.requests.push(what);
    s.headers.push(headers.clone());
    let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
    (auth != Some(&format!("Bot {TOKEN}"))).then(|| {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "message": "401: Unauthorized", "code": 0 })),
        )
    })
}

async fn me(State(f): State<Fake>, h: HeaderMap) -> Answer {
    if let Some(no) = seen(&f, "me".into(), &h) {
        return no;
    }
    let user = json!({ "id": BOT, "username": "Studio helper", "bot": true });
    (StatusCode::OK, Json(user))
}

async fn application(State(f): State<Fake>, h: HeaderMap) -> Answer {
    if let Some(no) = seen(&f, "application".into(), &h) {
        return no;
    }
    let app = json!({ "id": APP, "name": "Studio helper", "bot_public": true });
    (StatusCode::OK, Json(app))
}

async fn gateway_bot(State(f): State<Fake>, h: HeaderMap) -> Answer {
    if let Some(no) = seen(&f, "gateway".into(), &h) {
        return no;
    }
    let s = f.lock();
    let limit = json!({ "total": 1000, "remaining": s.starts_left, "reset_after": 5000, "max_concurrency": 1 });
    let body = json!({ "url": s.gateway_url, "shards": 1, "session_start_limit": limit });
    (StatusCode::OK, Json(body))
}

async fn channel(State(f): State<Fake>, Path(id): Path<String>, h: HeaderMap) -> Answer {
    if let Some(no) = seen(&f, format!("channel {id}"), &h) {
        return no;
    }
    let c = match id.as_str() {
        ROOM | OTHER_ROOM => json!({ "id": id, "type": 0, "guild_id": GUILD, "name": "team" }),
        OWNER_DM => json!({ "id": id, "type": 1 }),
        _ => {
            let body = json!({ "message": "Missing Access", "code": 50001 });
            return (StatusCode::FORBIDDEN, Json(body));
        }
    };
    (StatusCode::OK, Json(c))
}

async fn message(
    State(f): State<Fake>,
    Path(id): Path<String>,
    h: HeaderMap,
    Json(body): Json<Value>,
) -> Answer {
    if let Some(no) = seen(&f, format!("post {id}"), &h) {
        return no;
    }
    let mut s = f.lock();
    if !s.refuse_posts.is_empty() {
        let (code, body) = s.refuse_posts.remove(0);
        return (StatusCode::from_u16(code).unwrap(), Json(body));
    }
    s.posts.push((id, body));
    (StatusCode::OK, Json(json!({ "id": "1300000000000000999" })))
}

async fn socket(fake: Fake, stream: tokio::net::TcpStream) {
    let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
    let interval = {
        let mut s = fake.lock();
        s.connections += 1;
        s.interval_ms
    };
    let hello = json!({ "op": 10, "d": { "heartbeat_interval": interval } });
    ws.send(Message::text(hello.to_string())).await.unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel::<Push>();
    loop {
        tokio::select! {
            got = ws.next() => {
                let text = match got {
                    Some(Ok(Message::Text(t))) => t,
                    Some(Ok(Message::Close(c))) => {
                        let mut s = fake.lock();
                        s.closed.push(c.map(|c| c.code.into()));
                        break;
                    }
                    Some(Ok(_)) => continue,
                    _ => break,
                };
                let f: Value = serde_json::from_str(text.as_str()).unwrap();
                let answer = {
                    let mut s = fake.lock();
                    match f["op"].as_u64().unwrap() {
                        1 => {
                            s.heartbeats.push(f["d"].clone());
                            (!s.no_acks).then(|| json!({ "op": 11 }))
                        }
                        2 => {
                            s.identifies.push(f["d"].clone());
                            s.live = Some(tx.clone());
                            s.seq = 1;
                            let resume = s.resume_at.clone().unwrap_or(s.gateway_url.clone());
                            Some(json!({ "op": 0, "t": "READY", "s": 1, "d": {
                                "v": 10, "session_id": format!("session-{}", s.identifies.len()),
                                "resume_gateway_url": resume,
                                "user": { "id": BOT, "username": "Studio helper", "bot": true },
                                "guilds": [],
                            }}))
                        }
                        6 => {
                            s.resumes.push(f["d"].clone());
                            s.live = Some(tx.clone());
                            s.seq += 1;
                            Some(json!({ "op": 0, "t": "RESUMED", "s": s.seq, "d": {} }))
                        }
                        op => panic!("the bot sent op {op}"),
                    }
                };
                if let Some(a) = answer
                    && ws.send(Message::text(a.to_string())).await.is_err()
                {
                    break;
                }
            }
            Some(p) = rx.recv() => match p {
                Push::Raw(v) => ws.send(Message::text(v.to_string())).await.unwrap(),
                Push::Close(code) => {
                    let frame = CloseFrame { code: code.into(), reason: "".into() };
                    ws.close(Some(frame)).await.ok();
                    fake.lock().live = None;
                    return;
                }
                Push::Drop => break,
            }
        }
    }
    let mut s = fake.lock();
    if s.live.as_ref().is_some_and(|l| l.same_channel(&tx)) {
        s.live = None;
    }
}

/// How often each thing happened, for "nothing happened" checks.
pub fn counts(fake: &Fake) -> HashMap<&'static str, usize> {
    let s = fake.lock();
    HashMap::from([
        ("requests", s.requests.len()),
        ("connections", s.connections),
        ("posts", s.posts.len()),
    ])
}
