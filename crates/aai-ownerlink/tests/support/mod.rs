//! A loopback stand-in for the Telegram Bot API (getMe, getUpdates,
//! sendMessage, answerCallbackQuery) and a test harness. api.telegram.org is
//! never contacted.
#![allow(dead_code)]

use aai_gateway::{MemorySecretStore, SecretStore};
use aai_ownerlink::*;
use aai_security::ManualClock;
use async_trait::async_trait;
use axum::Router;
use axum::extract::{Json, Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use chrono::{TimeZone, Utc};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub const TOKEN: &str = "123456789:AAFakeOwnerLinkTokenForTests_abcdefghij";
pub const SECRET_PART: &str = "AAFakeOwnerLinkTokenForTests_abcdefghij";
pub const OWNER: i64 = 4242;
pub const STRANGER: i64 = 9999;

#[derive(Default)]
pub struct Inner {
    pub updates: Vec<Value>,
    pub sent: Vec<Value>,
    pub answers: Vec<Value>,
    pub methods: Vec<String>,
    pub offsets: Vec<Option<i64>>,
    pub fail_next: HashMap<String, Vec<(u16, Value)>>,
    pub next_message_id: i64,
}

#[derive(Clone, Default)]
pub struct Fake(pub Arc<Mutex<Inner>>);

impl Fake {
    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }
    pub fn requests(&self) -> usize {
        self.lock().methods.len()
    }
    pub fn count(&self, method: &str) -> usize {
        self.lock().methods.iter().filter(|m| *m == method).count()
    }
    pub fn sent(&self) -> Vec<Value> {
        self.lock().sent.clone()
    }
    pub fn answers(&self) -> Vec<Value> {
        self.lock().answers.clone()
    }
    pub fn fail(&self, method: &str, status: u16, body: Value) {
        self.lock()
            .fail_next
            .entry(method.into())
            .or_default()
            .push((status, body));
    }
    fn next_update_id(&self) -> i64 {
        self.lock().updates.len() as i64 + 1
    }
    /// A text message from `user` in a private (or group) chat.
    pub fn text(&self, user: i64, text: &str, private: bool) {
        let id = self.next_update_id();
        let chat = if private {
            json!({"id": user, "type": "private"})
        } else {
            json!({"id": -100, "type": "group"})
        };
        self.lock().updates.push(json!({
            "update_id": id,
            "message": {"message_id": 1000 + id, "from": {"id": user, "is_bot": false}, "chat": chat, "date": 0, "text": text}
        }));
    }
    /// A button press from `user` on message `message_id`.
    pub fn press(&self, user: i64, data: &str, message_id: i64) {
        let id = self.next_update_id();
        self.lock().updates.push(json!({
            "update_id": id,
            "callback_query": {"id": format!("cb{id}"), "from": {"id": user, "is_bot": false},
                "message": {"message_id": message_id, "chat": {"id": user, "type": "private"}, "date": 1},
                "chat_instance": "x", "data": data}
        }));
    }
}

async fn handle(
    State(fake): State<Fake>,
    Path((bot, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let mut s = fake.lock();
    s.methods.push(method.clone());
    if bot != format!("bot{TOKEN}") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"ok": false, "error_code": 401, "description": "Unauthorized"})),
        );
    }
    if let Some(list) = s.fail_next.get_mut(&method)
        && !list.is_empty()
    {
        let (code, body) = list.remove(0);
        return (StatusCode::from_u16(code).unwrap(), Json(body));
    }
    let result = match method.as_str() {
        "getMe" => json!({"id": 1, "is_bot": true, "first_name": "AmericanAI"}),
        "getUpdates" => {
            let offset = body.get("offset").and_then(Value::as_i64);
            s.offsets.push(offset);
            let from = offset.unwrap_or(0);
            json!(
                s.updates
                    .iter()
                    .filter(|u| u["update_id"].as_i64().unwrap() >= from)
                    .cloned()
                    .collect::<Vec<_>>()
            )
        }
        "sendMessage" => {
            s.next_message_id += 1;
            let id = 100 + s.next_message_id;
            let mut b = body.clone();
            b["message_id"] = json!(id);
            s.sent.push(b);
            json!({"message_id": id, "date": 0, "chat": {"id": body["chat_id"], "type": "private"}})
        }
        "answerCallbackQuery" => {
            s.answers.push(body);
            json!(true)
        }
        _ => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"ok": false, "error_code": 404, "description": "Not Found"})),
            );
        }
    };
    (StatusCode::OK, Json(json!({"ok": true, "result": result})))
}

pub async fn serve() -> (Fake, String) {
    let fake = Fake::default();
    let app = Router::new()
        .route("/{bot}/{method}", post(handle))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (fake, base)
}

#[derive(Default)]
pub struct Recorder {
    pub decisions: Mutex<Vec<ChannelDecision>>,
    pub stops: Mutex<Vec<StopRequest>>,
    pub audit: Mutex<Vec<LinkEvent>>,
    /// Answer like the app does while the desktop is locked.
    pub locked: std::sync::atomic::AtomicBool,
    /// Answer like the app does when it cannot save a stop.
    pub stop_unsaved: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl DecisionSink for Recorder {
    async fn decide(&self, d: &ChannelDecision) -> DecisionOutcome {
        if self.locked.load(std::sync::atomic::Ordering::SeqCst) {
            return DecisionOutcome::Locked;
        }
        self.decisions.lock().unwrap().push(d.clone());
        DecisionOutcome::Applied
    }
}
#[async_trait]
impl EmergencyStop for Recorder {
    async fn engage(&self, r: &StopRequest) -> StopReport {
        self.stops.lock().unwrap().push(r.clone());
        StopReport {
            saved: !self.stop_unsaved.load(std::sync::atomic::Ordering::SeqCst),
        }
    }
}
#[async_trait]
impl AuditSink for Recorder {
    async fn record(&self, e: &LinkEvent) {
        self.audit.lock().unwrap().push(e.clone());
    }
}

pub struct Harness {
    pub fake: Fake,
    pub link: Arc<OwnerLink>,
    pub rec: Arc<Recorder>,
    pub secrets: Arc<MemorySecretStore>,
    pub clock: ManualClock,
    pub db: aai_storage::Db,
    /// A real owner session (verified person), as the app creates it.
    pub owner: aai_security::Actor,
}

pub fn test_config() -> LinkConfig {
    LinkConfig {
        poll_timeout_secs: 0,
        ..LinkConfig::default()
    }
}

impl Harness {
    pub async fn new(cfg: LinkConfig) -> Self {
        let (fake, base) = serve().await;
        Self::with_base(fake, &base, cfg).await
    }

    pub async fn with_base(fake: Fake, base: &str, cfg: LinkConfig) -> Self {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let rec = Arc::new(Recorder::default());
        let secrets = Arc::new(MemorySecretStore::default());
        let clock = ManualClock::new(Utc.with_ymd_and_hms(2026, 12, 18, 9, 0, 0).unwrap());
        let hooks = Hooks {
            decisions: rec.clone(),
            stop: rec.clone(),
            audit: rec.clone(),
        };
        let link = Arc::new(OwnerLink::new(
            db.pool().clone(),
            secrets.clone(),
            Arc::new(TelegramFactory::with_base(base).unwrap()),
            hooks,
            Arc::new(clock.clone()),
            cfg,
        ));
        let owner = owner_session(&db).await;
        Self {
            fake,
            link,
            rec,
            secrets,
            clock,
            db,
            owner,
        }
    }

    pub fn stored_secret(&self) -> Option<String> {
        self.secrets
            .get(ChannelKind::Telegram.secret_ref())
            .unwrap()
    }

    /// Enable and pair OWNER.
    pub async fn paired(cfg: LinkConfig) -> Self {
        let h = Self::new(cfg).await;
        h.link.enable(&h.owner, TOKEN).await.unwrap();
        let code = h.link.begin_pairing(&h.owner).await.unwrap();
        h.fake.text(OWNER, &code.code, true);
        h.link.poll_once().await.unwrap();
        assert!(h.link.status().await.unwrap().paired);
        h.link.flush_outbox().await.unwrap();
        h
    }

    pub fn decisions(&self) -> Vec<ChannelDecision> {
        self.rec.decisions.lock().unwrap().clone()
    }

    pub async fn event_kinds(&self) -> Vec<String> {
        self.link
            .events(100)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect()
    }

    /// Every text value in the owner-link tables, for leak checks.
    pub async fn all_stored_text(&self) -> String {
        let mut out = String::new();
        for q in [
            "SELECT COALESCE(secret_ref,'') || hash_salt || COALESCE(sender_chat_id,'') || COALESCE(sender_hash,'') || COALESCE(last_error,'') FROM owner_link_channels",
            "SELECT detail || COALESCE(sender_hash,'') FROM owner_link_events",
            "SELECT body FROM owner_link_outbox",
            "SELECT token_hash FROM owner_link_tokens",
        ] {
            let rows: Vec<String> = sqlx::query_scalar(q)
                .fetch_all(self.db.pool())
                .await
                .unwrap();
            out.push_str(&rows.join("\n"));
        }
        out
    }
}

pub fn approval(id: &str, risk: aai_core::RiskLevel, destructive: bool) -> Notice {
    Notice::Approval(ApprovalNotice {
        approval_id: id.into(),
        approval_kind: "tool_call".into(),
        title: "Run the build".into(),
        employee: "Ada (Engineer)".into(),
        action_summary: "cargo build --release".into(),
        risk,
        destructive,
    })
}

/// (callback_data, label) of each button on a sent message.
pub fn buttons(msg: &Value) -> Vec<(String, String)> {
    msg["reply_markup"]["inline_keyboard"][0]
        .as_array()
        .map(|row| {
            row.iter()
                .map(|b| {
                    (
                        b["callback_data"].as_str().unwrap().to_string(),
                        b["text"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A real owner session, as the application's session layer creates it.
pub async fn owner_session(db: &aai_storage::Db) -> aai_security::Actor {
    let security = aai_security::SecurityService::new(
        db.clone(),
        aai_core::EventBus::default(),
        Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    authority.start_unlocked_session().await.unwrap().0.actor()
}

/// Signed-in desk sessions of an owner and of an Admin, a Manager, a Member
/// and a Viewer, made the way the app makes them (password sign-in).
pub async fn desk_people() -> Vec<(aai_security::Role, aai_security::Actor)> {
    use aai_security::{CompanyScope, NewCredential, NewUser, Role, Secret};
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let security = aai_security::SecurityService::new(
        db,
        aai_core::EventBus::default(),
        Arc::new(aai_security::MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    let owner_pw = "owner-Passw0rd-long";
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(owner_pw)))
        .await
        .unwrap();
    let login = |id, pw: &str| {
        let pw = Secret::new(pw.to_string());
        let authority = &authority;
        async move { authority.login(id, &pw).await.unwrap().0.actor() }
    };
    let owner = login(boot.owner.id, owner_pw).await;
    let mut people = vec![(Role::Owner, owner.clone())];
    for role in [Role::Admin, Role::Manager, Role::Member, Role::Viewer] {
        let pw = format!("{role:?}-Passw0rd-long");
        let user = security
            .create_user(
                &owner,
                NewUser {
                    display_name: format!("{role:?}"),
                    role,
                    // A manager covers listed companies only.
                    scope: match role {
                        Role::Manager => CompanyScope::only([aai_core::id::CompanyId::new()]),
                        _ => CompanyScope::All,
                    },
                    credential: NewCredential::password(pw.clone()),
                },
            )
            .await
            .unwrap();
        people.push((role, login(user.id, &pw).await));
    }
    people
}
