//! The Bridge Network page through AppCore: two application instances with
//! separate databases and credential stores, talking over loopback TCP. Every
//! step is one the page can do; the model server is a stand-in on loopback.
//! Two physical computers are not covered by this.

use aai_app::AppCore;
use aai_app::bridge::{
    BridgePermission, BridgeProblem, JoinFailure, JoinOutcome, MainProblem, PairedComputer,
};
use aai_bridge::identity::DeviceIdentity;
use aai_core::id::{AccountId, DeviceId};
use aai_gateway::{CallContext, ChatRequest, Message, NewAccount, ProviderKind};
use aai_security::{Actor, AuditQuery, SessionAuthority};
use axum::extract::State;
use axum::{Json, Router, routing};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

mod bridge_tasks;

const HERE: Ipv4Addr = Ipv4Addr::LOCALHOST;

/// The other computer's model server.
#[derive(Default)]
struct Model {
    asked: AtomicUsize,
    /// Never answer.
    hang: AtomicBool,
    /// What it says next; then always the same greeting.
    script: Mutex<VecDeque<Value>>,
    /// Everything it was sent.
    heard: Mutex<String>,
}

async fn complete(State(model): State<Arc<Model>>, body: String) -> Json<Value> {
    model.asked.fetch_add(1, Ordering::SeqCst);
    model.heard.lock().unwrap().push_str(&body);
    if model.hang.load(Ordering::SeqCst) {
        std::future::pending::<()>().await;
    }
    let next = model.script.lock().unwrap().pop_front();
    let message = next.unwrap_or_else(
        || json!({ "role": "assistant", "content": "Hello from the other computer" }),
    );
    let tool = message.get("tool_calls").is_some();
    Json(json!({
        "model": "tiny-chat",
        "choices": [{ "message": message, "finish_reason": if tool { "tool_calls" } else { "stop" } }],
        "usage": { "prompt_tokens": 5, "completion_tokens": 6 }
    }))
}

impl Model {
    async fn serve(self: &Arc<Self>) -> String {
        let models = || async {
            Json(json!({ "object": "list", "data": [
                { "id": "tiny-chat" }, { "id": "gpt-oss:120b-cloud" }
            ] }))
        };
        let app = Router::new()
            .route("/v1/models", routing::get(models))
            .route("/v1/chat/completions", routing::post(complete))
            .with_state(self.clone());
        let listener = tokio::net::TcpListener::bind((HERE, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{address}/v1")
    }
}

/// One computer with the app on it, as a new owner has it.
struct Pc {
    core: AppCore,
    owner: Actor,
    authority: SessionAuthority,
    _dir: tempfile::TempDir,
}

impl Pc {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
            .await
            .unwrap();
        let authority = core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let owner = authority.start_unlocked_session().await.unwrap().0.actor();
        core.start_bridge().await;
        Self {
            core,
            owner,
            authority,
            _dir: dir,
        }
    }

    async fn with_model() -> (Self, Arc<Model>) {
        let (pc, model) = (Self::new().await, Arc::new(Model::default()));
        let account = NewAccount {
            provider: ProviderKind::LlamaCpp,
            display_name: "On this PC".into(),
            base_url: Some(model.serve().await),
            api_key: None,
            account_group: None,
            priority: None,
            monthly_limit_usd: None,
        };
        let account = pc.core.gateway.add_account(account).await.unwrap();
        pc.core.discover_and_catalog(account.id).await.unwrap();
        // Its server does not say whether it can use tools; the owner had it checked.
        let checked = pc
            .core
            .catalog
            .record_tool_check(account.id, "tiny-chat", true, "called it");
        checked.await.unwrap();
        (pc, model)
    }

    /// A port no other test takes while this one has it closed. The app
    /// remembers the port it once got, so it is put where it remembers it.
    /// Below the range Windows gives out by itself.
    async fn keep_a_port(&self) {
        static NEXT: AtomicU16 = AtomicU16::new(0);
        let settings = self.core.db.settings();
        let known: Option<Value> = settings.get("bridge_network").await.unwrap();
        if known.is_some_and(|s| s["port"].is_u64()) {
            return;
        }
        // Another run of these tests has other numbers.
        let first = 20_000 + (std::process::id() % 400) as u16 * 50;
        let port = loop {
            let port = first + NEXT.fetch_add(1, Ordering::SeqCst);
            if std::net::TcpListener::bind((HERE, port)).is_ok() {
                break port;
            }
        };
        let chosen = json!({ "port": port });
        settings.set("bridge_network", &chosen).await.unwrap();
    }

    async fn status(&self) -> aai_app::bridge::BridgeStatus {
        self.core.bridge_status(&self.owner).await.unwrap()
    }

    /// The computer this one is paired with, seen from here.
    async fn other(&self) -> PairedComputer {
        let mut s = self.status().await;
        s.main.or_else(|| s.computers.pop()).expect("a pairing")
    }

    async fn code(&self) -> String {
        self.core.bridge_new_code(&self.owner).await.unwrap().code
    }

    async fn join(&self, code: &str) -> JoinOutcome {
        self.core.bridge_join(&self.owner, code).await.unwrap()
    }

    async fn confirm(&self) {
        let id = self.other().await.id;
        self.core.bridge_confirm(&self.owner, id).await.unwrap();
    }

    async fn allow_models(&self, allowed: bool) {
        let id = self.other().await.id;
        self.core
            .bridge_set_permission(&self.owner, id, BridgePermission::Models, allowed)
            .await
            .unwrap();
    }

    /// The account through which the companies here use the other computer.
    async fn remote_account(&self) -> Option<AccountId> {
        let accounts = self.core.gateway.accounts().await.unwrap();
        accounts
            .iter()
            .find(|a| a.provider == ProviderKind::PairedDevice && a.enabled)
            .map(|a| a.id)
    }

    async fn remote_models(&self) -> Vec<String> {
        let Some(account) = self.remote_account().await else {
            return Vec::new();
        };
        let models = self.core.gateway.models(Some(account)).await.unwrap();
        models
            .into_iter()
            .filter(|m| m.available)
            .map(|m| m.info.model_id)
            .collect()
    }

    async fn ask(&self, account: AccountId) -> Result<String, String> {
        let request = ChatRequest {
            model: "tiny-chat".into(),
            messages: vec![Message::user("Hello?")],
            ..Default::default()
        };
        let answer = self
            .core
            .gateway
            .chat(account, &request, &CallContext::default())
            .await;
        answer.map(|a| a.text()).map_err(|e| e.to_string())
    }
}

/// Generous: a busy build machine can stall for seconds.
async fn until<F: Future<Output = bool>>(what: &str, mut check: impl FnMut() -> F) {
    for _ in 0..1200 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// Every value of every table, bytes as hex, in lower case.
async fn everything_stored(pool: &sqlx::SqlitePool) -> String {
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT m.name, group_concat('quote(\"' || c.name || '\")', '||') \
         FROM sqlite_master m JOIN pragma_table_info(m.name) c \
         WHERE m.type = 'table' AND m.sql NOT LIKE 'CREATE VIRTUAL%' GROUP BY m.name",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    let mut all = String::new();
    for (table, values) in columns {
        let read = format!("SELECT {values} FROM \"{table}\"");
        let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(read))
            .fetch_all(pool)
            .await
            .unwrap();
        all.push_str(&rows.join("\n").to_lowercase());
    }
    all
}

fn port_is_open(address: SocketAddr) -> bool {
    std::net::TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok()
}

/// Paired, not confirmed yet.
async fn linked(main: &Pc, other: &Pc) {
    main.keep_a_port().await;
    main.core
        .bridge_accept_computers(&main.owner, HERE)
        .await
        .unwrap();
    let outcome = other.join(&main.code().await).await;
    assert!(matches!(outcome, JoinOutcome::Linked { .. }), "{outcome:?}");
}

/// Paired, confirmed, both permissions given, and the model known here.
async fn sharing() -> (Pc, Pc, Arc<Model>) {
    let (main, (other, model)) = (Pc::new().await, Pc::with_model().await);
    linked(&main, &other).await;
    main.confirm().await;
    other.confirm().await;
    main.allow_models(true).await;
    other.allow_models(true).await;
    until("the model is listed", || async {
        main.remote_models().await == ["tiny-chat"]
    })
    .await;
    (main, other, model)
}

#[tokio::test]
async fn nothing_is_open_or_stored_until_the_owner_turns_it_on() {
    let pc = Pc::new().await;
    let s = pc.status().await;
    assert!(!s.on && !s.accepts_computers && s.listening.is_none());
    assert!(s.computers.is_empty() && s.main.is_none() && s.problem.is_none());
    let identities: i64 = sqlx::query_scalar("SELECT count(*) FROM bridge_local_device")
        .fetch_one(pc.core.db.pool())
        .await
        .unwrap();
    assert_eq!(identities, 0);
    // No code without an open port, no public address, and only the owner.
    assert!(pc.core.bridge_new_code(&pc.owner).await.is_err());
    for ip in ["0.0.0.0", "8.8.8.8"] {
        let ip = ip.parse().unwrap();
        assert!(
            pc.core
                .bridge_accept_computers(&pc.owner, ip)
                .await
                .is_err()
        );
    }
    let system = Actor::System;
    assert!(
        pc.core
            .bridge_accept_computers(&system, HERE)
            .await
            .is_err()
    );
    assert!(pc.core.bridge_set_on(&system, true).await.is_err());
    assert!(pc.core.bridge_join(&system, "x").await.is_err());
    assert!(pc.status().await.listening.is_none());
}

/// What the owner does from two new installations to the first answer.
#[tokio::test]
async fn a_company_here_uses_a_model_running_on_the_other_computer() {
    let (main, (other, model)) = (Pc::new().await, Pc::with_model().await);
    linked(&main, &other).await;

    // Both screens show one number, and nothing is allowed before it.
    let (there, here) = (main.other().await, other.other().await);
    assert!(there.waiting && here.waiting);
    assert!(there.check_number.is_some());
    assert_eq!(there.check_number, here.check_number);
    let early = main
        .core
        .bridge_set_permission(&main.owner, there.id, BridgePermission::Models, true)
        .await;
    assert!(early.is_err());
    main.confirm().await;
    other.confirm().await;

    // The least: reports, no models on either side.
    let (there, here) = (main.other().await, other.other().await);
    assert!(there.reports_allowed && here.reports_allowed);
    assert!(!there.models_allowed && !here.models_allowed);
    assert!(main.remote_account().await.is_none());

    // One side alone is not enough.
    main.allow_models(true).await;
    until("connected", || async { main.other().await.connected }).await;
    assert!(main.other().await.models.is_empty());
    assert!(main.remote_models().await.is_empty());
    let account = main.remote_account().await.expect("switched on here");
    assert!(main.ask(account).await.is_err());
    assert_eq!(model.asked.load(Ordering::SeqCst), 0);

    other.allow_models(true).await;
    until("the model is listed", || async {
        !main.remote_models().await.is_empty()
    })
    .await;
    // Not the one its server passes on to a cloud.
    assert_eq!(main.remote_models().await, ["tiny-chat"]);
    assert_eq!(other.status().await.own_models, ["tiny-chat"]);
    let answer = main.ask(account).await.unwrap();
    assert_eq!(answer, "Hello from the other computer");
    assert_eq!(model.asked.load(Ordering::SeqCst), 1);

    // The other computer never got at the models here, nor has an account.
    assert!(other.remote_account().await.is_none());

    // Taking the permission away on either side ends it.
    other.allow_models(false).await;
    assert!(main.ask(account).await.is_err());
    until("the model is gone", || async {
        main.other().await.models.is_empty()
    })
    .await;
    other.allow_models(true).await;
    until("the model is back", || async {
        main.remote_models().await == ["tiny-chat"]
    })
    .await;
    main.allow_models(false).await;
    assert!(main.remote_account().await.is_none());
    assert!(main.ask(account).await.is_err());
    assert_eq!(model.asked.load(Ordering::SeqCst), 1);

    // The key and the codes are in no table, and the owner's steps on record.
    for pc in [&main, &other] {
        let trail = pc
            .core
            .security
            .query_audit(&pc.owner, &AuditQuery::default())
            .await
            .unwrap();
        let actions: Vec<_> = trail.entries.into_iter().map(|e| e.action).collect();
        assert!(actions.iter().filter(|a| *a == "device.pair").count() >= 4);
        let own: String = sqlx::query_scalar("SELECT device_id FROM bridge_local_device")
            .fetch_one(pc.core.db.pool())
            .await
            .unwrap();
        let reference = DeviceIdentity::key_reference(own.parse().unwrap());
        let key = pc.core.secrets.get(&reference).unwrap().unwrap();
        let stored = everything_stored(pc.core.db.pool()).await;
        assert!(stored.contains(&own), "the tables were not read");
        assert!(
            !stored.contains(&key.to_lowercase()),
            "the private key is in the database"
        );
        assert!(
            !stored.contains("aaib1-"),
            "a pairing code is in the database"
        );
    }
}

#[tokio::test]
async fn a_code_works_once_and_a_wrong_one_not_at_all() {
    let (main, other, third) = (Pc::new().await, Pc::new().await, Pc::new().await);
    let failed = |why| JoinOutcome::Failed { why };
    main.core
        .bridge_accept_computers(&main.owner, HERE)
        .await
        .unwrap();
    let port = main.status().await.listening.unwrap().port();

    assert_eq!(other.join("hello").await, failed(JoinFailure::NotACode));
    let replaced = main.code().await;
    let code = main.code().await;
    assert_eq!(
        other.join(&replaced).await,
        failed(JoinFailure::CodeRefused)
    );
    assert_eq!(main.join(&code).await, failed(JoinFailure::OwnCode));
    // The right address with a ticket for another computer.
    third
        .core
        .bridge_accept_computers(&third.owner, HERE)
        .await
        .unwrap();
    let foreign = third.code().await;
    let (_, ticket) = foreign.split_once('/').unwrap();
    assert_eq!(
        other.join(&format!("127.0.0.1:{port}/{ticket}")).await,
        failed(JoinFailure::AnotherComputer)
    );
    // Nobody is there.
    let (_, ticket) = code.split_once('/').unwrap();
    assert_eq!(
        other.join(&format!("127.0.0.1:1/{ticket}")).await,
        failed(JoinFailure::NotReachable)
    );
    assert!(main.status().await.computers.is_empty());

    assert!(matches!(
        other.join(&code).await,
        JoinOutcome::Linked { .. }
    ));
    assert_eq!(third.join(&code).await, failed(JoinFailure::CodeRefused));
    assert_eq!(main.status().await.computers.len(), 1);
    assert!(main.status().await.code_expires_at.is_none());
    let again = main.code().await;
    assert_eq!(other.join(&again).await, failed(JoinFailure::AlreadyLinked));

    main.core.bridge_cancel_code(&main.owner).await.unwrap();
    assert_eq!(third.join(&again).await, failed(JoinFailure::CodeRefused));
}

#[tokio::test]
async fn a_removed_computer_is_cut_off_at_once_and_stays_out() {
    let (main, other, model) = sharing().await;
    let account = main.remote_account().await.unwrap();
    model.hang.store(true, Ordering::SeqCst);
    let asking = {
        let core = main.core.clone();
        tokio::spawn(async move {
            let request = ChatRequest {
                model: "tiny-chat".into(),
                messages: vec![Message::user("Hello?")],
                ..Default::default()
            };
            core.gateway
                .chat(account, &request, &CallContext::default())
                .await
        })
    };
    until("the model is asked", || async {
        model.asked.load(Ordering::SeqCst) == 1
    })
    .await;

    let id = main.other().await.id;
    main.core.bridge_remove(&main.owner, id).await.unwrap();
    let cut = tokio::time::timeout(Duration::from_secs(20), asking).await;
    assert!(cut.expect("the request ended").unwrap().is_err());
    assert!(main.status().await.computers.is_empty());
    assert!(main.core.gateway.account(account).await.is_err());

    // It is told it was removed and stops trying.
    until("the other side knows", || async {
        let s = other.status().await;
        s.main_problem == Some(MainProblem::RemovedThere) && !s.main.unwrap().connected
    })
    .await;
    // Removing works on the other side too, and a new code links them again.
    // Here from the finding of the security check.
    let fix = aai_checkup::FixAction::RevokeBridgePeer {
        device_id: other.other().await.id.to_string(),
    };
    let fixed = other.core.checkup_apply_fix(&other.owner, &fix).await;
    fixed.unwrap();
    assert!(other.status().await.main.is_none());
    linked(&main, &other).await;
    assert!(!main.other().await.models_allowed, "nothing is remembered");
    assert!(main.other().await.waiting);
}

#[tokio::test]
async fn the_computer_that_shares_can_leave_by_itself() {
    let (main, other, model) = sharing().await;
    let account = main.remote_account().await.unwrap();
    let id = other.other().await.id;
    other.core.bridge_remove(&other.owner, id).await.unwrap();
    until("gone from here", || async { !main.other().await.connected }).await;
    assert!(main.ask(account).await.is_err());
    assert_eq!(model.asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn they_find_each_other_again_after_the_connection_was_lost() {
    let (main, other, _model) = sharing().await;
    let account = main.remote_account().await.unwrap();
    let address = main.status().await.listening.unwrap();

    main.core.bridge_set_on(&main.owner, false).await.unwrap();
    assert!(!main.other().await.connected);
    assert!(!port_is_open(address));
    assert!(main.ask(account).await.is_err());
    until("the other side noticed", || async {
        !other.other().await.connected
    })
    .await;

    main.core.bridge_set_on(&main.owner, true).await.unwrap();
    assert_eq!(main.status().await.listening, Some(address));
    until("the model answers again", || async {
        main.ask(account).await.is_ok()
    })
    .await;
}

#[tokio::test]
async fn the_emergency_stop_closes_the_bridge_on_either_side() {
    let (main, other, model) = sharing().await;
    let account = main.remote_account().await.unwrap();
    let address = main.status().await.listening.unwrap();

    main.core.set_emergency_stop(true).await.unwrap();
    let s = main.status().await;
    assert!(s.on && s.stopped && s.listening.is_none());
    assert!(!port_is_open(address));
    assert!(main.ask(account).await.is_err());
    until("cut off", || async {
        !main.other().await.connected && !other.other().await.connected
    })
    .await;
    // Nothing on the page opens it while the stop holds.
    let owner = &main.owner;
    assert!(main.core.bridge_set_on(owner, true).await.is_err());
    assert!(
        main.core
            .bridge_accept_computers(owner, HERE)
            .await
            .is_err()
    );
    assert!(main.core.bridge_new_code(owner).await.is_err());
    main.core.start_bridge().await;
    assert!(main.status().await.listening.is_none());

    main.core.set_emergency_stop(false).await.unwrap();
    until("open again", || async { main.ask(account).await.is_ok() }).await;

    // The other computer's own stop: it answers nobody.
    let asked = model.asked.load(Ordering::SeqCst);
    other.core.set_emergency_stop(true).await.unwrap();
    assert!(!other.other().await.connected);
    assert!(main.ask(account).await.is_err());
    assert_eq!(model.asked.load(Ordering::SeqCst), asked);
    other.core.set_emergency_stop(false).await.unwrap();
    until("it answers again", || async {
        main.ask(account).await.is_ok()
    })
    .await;
}

/// A restart keeps the pairing, and a port someone else took is reported.
#[tokio::test]
async fn it_comes_back_after_a_restart() {
    let (main, other, _model) = sharing().await;
    let account = main.remote_account().await.unwrap();
    let address = main.status().await.listening.unwrap();
    // The old instance ends: its port and connections close.
    main.core.bridge_set_on(&main.owner, false).await.unwrap();
    let mut settings: Value = main
        .core
        .db
        .settings()
        .get("bridge_network")
        .await
        .unwrap()
        .unwrap();
    settings["on"] = true.into();
    main.core
        .db
        .settings()
        .set("bridge_network", &settings)
        .await
        .unwrap();
    let taken = tokio::net::TcpListener::bind(address).await.unwrap();

    let restarted = AppCore::assemble(
        main.core.db.clone(),
        main.core.secrets.clone(),
        main._dir.path().join("ws"),
    )
    .await
    .unwrap();
    restarted.start_bridge().await;
    let s = restarted.bridge_status(&main.owner).await.unwrap();
    assert!(s.listening.is_none());
    assert_eq!(s.problem, Some(BridgeProblem::PortInUse));

    drop(taken);
    // By itself, a little later; here right away.
    restarted.start_bridge().await;
    assert_eq!(
        restarted
            .bridge_status(&main.owner)
            .await
            .unwrap()
            .listening,
        Some(address)
    );
    let id: DeviceId = restarted
        .bridge_status(&main.owner)
        .await
        .unwrap()
        .computers[0]
        .id;
    until("connected", || async {
        let s = restarted.bridge_status(&main.owner).await.unwrap();
        s.computers[0].id == id && s.computers[0].connected && other.other().await.connected
    })
    .await;
    assert!(restarted.gateway.account(account).await.unwrap().enabled);
}

/// The database without its credential store, as on another computer.
#[tokio::test]
async fn a_lost_key_is_reported_and_starting_over_helps() {
    let main = Pc::new().await;
    main.core
        .bridge_accept_computers(&main.owner, HERE)
        .await
        .unwrap();
    main.core.bridge_set_on(&main.owner, false).await.unwrap();
    let mut settings: Value = main
        .core
        .db
        .settings()
        .get("bridge_network")
        .await
        .unwrap()
        .unwrap();
    settings["on"] = true.into();
    main.core
        .db
        .settings()
        .set("bridge_network", &settings)
        .await
        .unwrap();

    let moved = AppCore::assemble(
        main.core.db.clone(),
        Arc::new(aai_gateway::MemorySecretStore::default()),
        main._dir.path().join("ws"),
    )
    .await
    .unwrap();
    moved.start_bridge().await;
    let s = moved.bridge_status(&main.owner).await.unwrap();
    assert_eq!(s.problem, Some(BridgeProblem::KeyMissing));
    assert!(s.listening.is_none());
    moved.bridge_start_over(&main.owner).await.unwrap();
    let s = moved.bridge_status(&main.owner).await.unwrap();
    assert!(!s.on && s.problem.is_none() && s.computers.is_empty());
    moved
        .bridge_accept_computers(&main.owner, HERE)
        .await
        .unwrap();
    assert!(
        moved
            .bridge_status(&main.owner)
            .await
            .unwrap()
            .listening
            .is_some()
    );
}
