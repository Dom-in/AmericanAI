//! "Continue with ChatGPT" end to end against a fake OpenAI on this
//! computer. No real sign-in is made and no OpenAI server is contacted.

mod fake;

use aai_core::EventBus;
use aai_core::id::{AccountId, EmployeeId};
use aai_gateway::chatgpt::{FinishPage, PlanState};
use aai_gateway::*;
use aai_storage::Db;
use fake::{Fake, query};
use serde_json::json;
use std::sync::Arc;

struct World {
    gw: Gateway,
    fake: Fake,
    secrets: Arc<MemorySecretStore>,
    db: Db,
}

async fn world() -> World {
    let fake = Fake::start().await;
    let db = Db::open_in_memory().await.unwrap();
    let secrets = Arc::new(MemorySecretStore::default());
    let gw = Gateway::new(&db, secrets.clone(), EventBus::default());
    gw.use_local_chatgpt_server(&fake.base).unwrap();
    World {
        gw,
        fake,
        secrets,
        db,
    }
}

impl World {
    /// Play the browser: follow the authorize address and the redirect.
    async fn sign_in(&self, returning: Option<AccountId>) -> Result<ProviderAccount, GatewayError> {
        let prepared = self.gw.prepare_chatgpt_sign_in(returning).await?;
        let url = prepared.url().to_string();
        let browser = tokio::spawn(async move { reqwest::get(url).await.unwrap().status() });
        let r = self
            .gw
            .finish_chatgpt_sign_in(prepared, &FinishPage::default())
            .await;
        assert_eq!(browser.await.unwrap(), 200);
        r
    }

    async fn state(&self, id: AccountId) -> PlanState {
        let all = self.gw.chatgpt_accounts().await.unwrap();
        all.iter().find(|a| a.account_id == id).unwrap().state
    }
}

fn ask() -> ChatRequest {
    ChatRequest {
        model: "gpt-a".into(),
        messages: vec![Message::user("hi")],
        ..Default::default()
    }
}

fn owner_chat() -> CallContext {
    CallContext {
        purpose: Some("chat".into()),
        by_owner: Some(true),
        ..Default::default()
    }
}

fn switch_on() -> AccountPatch {
    AccountPatch {
        enabled: Some(true),
        ..Default::default()
    }
}

#[tokio::test]
async fn sign_in_list_models_and_answer() {
    let w = world().await;
    let a = w.sign_in(None).await.unwrap();
    assert_eq!(a.provider, ProviderKind::ChatGptPlan);
    assert!(a.enabled);

    let asked = w.fake.authorize_requests().remove(0);
    let q = |k: &str| query(&asked, k);
    assert_eq!(q("client_id").as_deref(), Some("dynamic_agent_client"));
    assert_eq!(q("agent_name_hint").as_deref(), Some("AmericanAI"));
    assert_eq!(q("code_challenge_method").as_deref(), Some("S256"));
    assert_eq!(
        q("scope").as_deref(),
        Some("openid profile email offline_access resource.invoke chatgpt.tokens.use.direct")
    );
    let redirect = q("redirect_uri").unwrap();
    assert!(redirect.starts_with("http://127.0.0.1:") && redirect.ends_with("/auth/callback"));
    assert!(q("ext_agent_host_id").unwrap().starts_with("urn:uuid:"));
    assert_eq!(q("prompt"), None);

    w.gw.discover_models(a.id).await.unwrap();
    let models = w.gw.models(Some(a.id)).await.unwrap();
    assert_eq!(models.len(), 1, "hidden models are not listed");
    assert_eq!(models[0].info.display_name, "GPT A");
    assert!(models[0].info.pricing.is_none());

    let r = w.gw.chat(a.id, &ask(), &owner_chat()).await.unwrap();
    assert_eq!(r.text(), "Hello world");
    let body = w.fake.responses_bodies().remove(0);
    assert_eq!(body["store"], false);
    assert_eq!(body["stream"], true);
    assert_eq!(w.state(a.id).await, PlanState::Ready);
}

#[tokio::test]
async fn the_database_holds_no_token() {
    let w = world().await;
    let a = w.sign_in(None).await.unwrap();
    w.gw.chat(a.id, &ask(), &owner_chat()).await.unwrap();
    let saved: (String, String) = sqlx::query_as(
        "SELECT (SELECT group_concat(secret_ref || health || display_name) FROM provider_accounts),
                (SELECT group_concat(client_id || subject || email || scopes) FROM chatgpt_plan_accounts)",
    )
    .fetch_one(w.db.pool())
    .await
    .unwrap();
    for text in [saved.0, saved.1] {
        assert!(!text.is_empty());
        assert!(
            !text.contains("access-") && !text.contains("refresh-"),
            "{text}"
        );
    }
}

#[tokio::test]
async fn employees_need_the_owners_consent() {
    let w = world().await;
    let a = w.sign_in(None).await.unwrap();
    let working = CallContext {
        employee_id: Some(EmployeeId::new()),
        purpose: Some("chat".into()),
        ..Default::default()
    };
    let e = w.gw.chat(a.id, &ask(), &working).await.unwrap_err();
    assert!(e.to_string().contains("work on their own"), "{e}");
    let Err(e) = w.gw.chat_stream(a.id, &ask(), &working).await else {
        panic!("the stream was not refused")
    };
    assert!(e.to_string().contains("work on their own"), "{e}");
    assert!(w.fake.responses_bodies().is_empty(), "nothing was sent");
    assert_eq!(w.state(a.id).await, PlanState::Ready, "not a failure");

    w.gw.set_chatgpt_background_use(a.id, true).await.unwrap();
    w.gw.chat(a.id, &ask(), &working).await.unwrap();

    let peer = CallContext {
        purpose: Some("bridge_peer".into()),
        ..Default::default()
    };
    let e = w.gw.chat(a.id, &ask(), &peer).await.unwrap_err();
    assert!(e.to_string().contains("paired computer"), "{e}");
}

#[tokio::test]
async fn only_the_owner_may_click_their_way_onto_the_plan() {
    let w = world().await;
    let a = w.sign_in(None).await.unwrap();
    // Even allowed background use does not open it to another person.
    w.gw.set_chatgpt_background_use(a.id, true).await.unwrap();
    for purpose in ["chat", "assistant", "tool_check"] {
        let admin = CallContext {
            purpose: Some(purpose.into()),
            by_owner: Some(false),
            ..Default::default()
        };
        let e = w.gw.chat(a.id, &ask(), &admin).await.unwrap_err();
        assert!(e.to_string().contains("Only the owner"), "{purpose}: {e}");
        let Err(e) = w.gw.chat_stream(a.id, &ask(), &admin).await else {
            panic!("{purpose}: the stream was not refused")
        };
        assert!(e.to_string().contains("Only the owner"), "{purpose}: {e}");
    }
    assert!(w.fake.responses_bodies().is_empty(), "nothing was sent");
    assert_eq!(w.state(a.id).await, PlanState::Ready, "not a failure");

    // Nobody clicked: that is background use, which needs the owner's consent.
    w.gw.set_chatgpt_background_use(a.id, false).await.unwrap();
    let nobody = CallContext {
        purpose: Some("chat".into()),
        ..Default::default()
    };
    let e = w.gw.chat(a.id, &ask(), &nobody).await.unwrap_err();
    assert!(e.to_string().contains("work on their own"), "{e}");
    w.gw.chat(a.id, &ask(), &owner_chat()).await.unwrap();
}

#[tokio::test]
async fn limit_and_not_eligible_are_said_plainly() {
    let w = world().await;
    let a = w.sign_in(None).await.unwrap();
    for (status, code, state) in [
        (
            429,
            "subscription_sharing_usage_limit_exceeded",
            PlanState::LimitReached,
        ),
        (
            403,
            "subscription_sharing_user_not_eligible",
            PlanState::NotEligible,
        ),
    ] {
        w.fake
            .fail_next(status, json!({"error": {"code": code, "message": "m"}}));
        let e = w.gw.chat(a.id, &ask(), &owner_chat()).await.unwrap_err();
        assert!(e.to_string().contains(code), "{e}");
        assert_eq!(w.state(a.id).await, state);
    }
}

/// What a free account can meet: the refusal when the models are listed right
/// after the sign-in, and again at a message. Each is said for what it is,
/// asked once, and never answered with another sign-in.
#[tokio::test]
async fn a_refused_account_is_told_so_and_nothing_is_repeated() {
    let code = |c: &str| json!({"error": {"code": c, "message": "m"}});
    for (body, said, state) in [
        (
            code("subscription_sharing_user_not_eligible"),
            "cannot be used in other apps",
            PlanState::NotEligible,
        ),
        (
            json!({"detail": "region not supported"}),
            "region not supported",
            PlanState::RefusedHere,
        ),
        (
            code("chatpass_v2_scope_not_authorized"),
            "this app may not use it",
            PlanState::RefusedHere,
        ),
    ] {
        let w = world().await;
        w.fake.refuse_all(403, body);
        let a = w.sign_in(None).await.unwrap();
        let e = w.gw.discover_models(a.id).await.unwrap_err();
        assert!(e.to_string().contains(said), "{e}");
        assert_eq!(w.state(a.id).await, state);
        assert_eq!(w.fake.asked(), 1, "not retried");

        let e = w.gw.chat(a.id, &ask(), &owner_chat()).await.unwrap_err();
        assert!(e.to_string().contains(said), "{e}");
        assert_eq!(w.state(a.id).await, state);
        assert_eq!(w.fake.asked(), 2, "not retried");
        assert_eq!(w.fake.authorize_requests().len(), 1);
        assert!(w.fake.grants("refresh_token").is_empty());
    }
}

#[tokio::test]
async fn parallel_requests_renew_once() {
    let w = world().await;
    w.fake.token_lifetime(1);
    let a = w.sign_in(None).await.unwrap();
    w.fake.token_lifetime(3600);
    let calls = (0..6).map(|_| {
        let gw = w.gw.clone();
        async move { gw.chat(a.id, &ask(), &owner_chat()).await }
    });
    for r in futures::future::join_all(calls).await {
        r.unwrap();
    }
    let refreshes = w.fake.grants("refresh_token");
    assert_eq!(refreshes.len(), 1, "a rotating token is used once");
    assert_eq!(refreshes[0]["client_id"], "oaiapp_1");
    assert!(refreshes[0].get("scope").is_none());
}

#[tokio::test]
async fn an_ended_session_asks_to_sign_in_again_and_keeps_the_client() {
    let w = world().await;
    w.fake.token_lifetime(1);
    let a = w.sign_in(None).await.unwrap();
    w.fake.refuse_refresh(400, "refresh_token_invalidated");
    let e = w.gw.chat(a.id, &ask(), &owner_chat()).await.unwrap_err();
    assert!(e.to_string().contains("sign in again"), "{e}");
    assert_eq!(w.state(a.id).await, PlanState::SignedOut);

    w.fake.token_lifetime(3600);
    let again = w.sign_in(Some(a.id)).await.unwrap();
    assert_eq!(again.id, a.id);
    assert_eq!(w.gw.chatgpt_accounts().await.unwrap().len(), 1);
    let asked = w.fake.authorize_requests();
    assert_eq!(query(&asked[1], "client_id").as_deref(), Some("oaiapp_1"));
    assert_eq!(query(&asked[1], "agent_name_hint"), None);
    assert_eq!(
        query(&asked[1], "login_hint").as_deref(),
        Some("one@example.com")
    );
    let host = |i: usize| query(&asked[i], "ext_agent_host_id");
    assert_eq!(host(0), host(1), "one host id per computer");
}

#[tokio::test]
async fn a_temporary_failure_keeps_the_sign_in() {
    let w = world().await;
    w.fake.token_lifetime(1);
    let a = w.sign_in(None).await.unwrap();
    w.fake.refuse_refresh(503, "temporarily_unavailable");
    assert!(w.gw.chat(a.id, &ask(), &owner_chat()).await.is_err());
    assert_ne!(w.state(a.id).await, PlanState::SignedOut);
    w.gw.chat(a.id, &ask(), &owner_chat()).await.unwrap();
}

#[tokio::test]
async fn declining_creates_nothing_and_a_plain_sign_in_cannot_send() {
    let w = world().await;
    w.fake.decline();
    let e = w.sign_in(None).await.unwrap_err();
    assert!(e.to_string().contains("did not allow"), "{e}");
    assert!(w.gw.accounts().await.unwrap().is_empty());

    w.fake.grant_scopes("openid profile email offline_access");
    let a = w.sign_in(None).await.unwrap();
    assert!(!a.enabled);
    assert_eq!(w.state(a.id).await, PlanState::PlanNotAllowed);
    assert!(w.gw.chat(a.id, &ask(), &owner_chat()).await.is_err());
    assert!(w.gw.update_account(a.id, switch_on()).await.is_err());
    assert!(w.fake.responses_bodies().is_empty());

    // Asking again shows the permission screen again.
    w.fake.grant_all_scopes();
    assert!(w.sign_in(Some(a.id)).await.unwrap().enabled);
    let asked = w.fake.authorize_requests().pop().unwrap();
    assert_eq!(query(&asked, "prompt").as_deref(), Some("consent"));
}

#[tokio::test]
async fn forged_identities_are_refused_and_revoked() {
    for tamper in ["signature", "nonce", "aud", "iss", "exp", "alg"] {
        let w = world().await;
        w.fake.tamper(tamper);
        let e = w.sign_in(None).await.unwrap_err();
        assert!(
            e.to_string().contains("could not be verified"),
            "{tamper}: {e}"
        );
        assert!(w.gw.accounts().await.unwrap().is_empty(), "{tamper}");
        assert_eq!(w.fake.revoked().len(), 1, "{tamper}");
    }
}

#[tokio::test]
async fn another_person_cannot_take_over_a_saved_account() {
    let w = world().await;
    let a = w.sign_in(None).await.unwrap();
    w.fake.person("two");
    let e = w.sign_in(Some(a.id)).await.unwrap_err();
    assert!(e.to_string().contains("different ChatGPT account"), "{e}");
    let saved = w.gw.chatgpt_accounts().await.unwrap().remove(0);
    assert_eq!(saved.email.as_deref(), Some("one@example.com"));
    w.gw.chat(a.id, &ask(), &owner_chat()).await.unwrap();
}

#[tokio::test]
async fn only_one_chatgpt_account_is_ever_in_use() {
    let w = world().await;
    let one = w.sign_in(None).await.unwrap();
    w.fake.person("two");
    let two = w.sign_in(None).await.unwrap();
    assert!(!w.gw.account(one.id).await.unwrap().enabled);
    assert!(w.gw.account(two.id).await.unwrap().enabled);
    assert!(w.gw.chat(one.id, &ask(), &owner_chat()).await.is_err());

    w.gw.update_account(one.id, switch_on()).await.unwrap();
    assert!(!w.gw.account(two.id).await.unwrap().enabled);
    w.gw.chat(one.id, &ask(), &owner_chat()).await.unwrap();
}

#[tokio::test]
async fn signing_out_revokes_and_forgets() {
    let w = world().await;
    let a = w.sign_in(None).await.unwrap();
    let r = w.gw.sign_out_chatgpt(a.id).await.unwrap();
    assert!(r.confirmed_by_openai);
    let revoked = w.fake.revoked().remove(0);
    assert_eq!(revoked["token_type_hint"], "refresh_token");
    assert_eq!(revoked["client_id"], "oaiapp_1");
    assert_eq!(w.state(a.id).await, PlanState::SignedOut);
    assert_eq!(w.secrets.get(&a.secret_ref()).unwrap(), None);
    assert!(w.gw.chat(a.id, &ask(), &owner_chat()).await.is_err());

    // Removing an account ends its session too.
    let b = w.sign_in(Some(a.id)).await.unwrap();
    w.gw.remove_account(b.id).await.unwrap();
    assert_eq!(w.fake.revoked().len(), 2);
    assert!(w.gw.chatgpt_accounts().await.unwrap().is_empty());
}

#[tokio::test]
async fn one_attempt_at_a_time_and_it_can_be_cancelled() {
    let w = world().await;
    let first = w.gw.prepare_chatgpt_sign_in(None).await.unwrap();
    assert!(w.gw.prepare_chatgpt_sign_in(None).await.is_err());
    let gw = w.gw.clone();
    let waiting = tokio::spawn(async move {
        gw.finish_chatgpt_sign_in(first, &FinishPage::default())
            .await
    });
    assert!(w.gw.cancel_chatgpt_sign_in());
    let e = waiting.await.unwrap().unwrap_err();
    assert!(e.to_string().contains("cancelled"), "{e}");
    assert!(!w.gw.cancel_chatgpt_sign_in(), "nothing is waiting");
    w.sign_in(None).await.unwrap();
}

#[tokio::test]
async fn a_key_or_address_can_never_be_set_by_hand() {
    let w = world().await;
    let by_hand = NewAccount {
        provider: ProviderKind::ChatGptPlan,
        display_name: "x".into(),
        base_url: Some("https://evil.example".into()),
        api_key: Some("sk-x".into()),
        account_group: None,
        priority: None,
        monthly_limit_usd: None,
    };
    assert!(w.gw.add_account(by_hand).await.is_err());
    let a = w.sign_in(None).await.unwrap();
    for patch in [
        AccountPatch {
            base_url: Some(Some("https://evil.example".into())),
            ..Default::default()
        },
        AccountPatch {
            api_key: Some("sk-x".into()),
            ..Default::default()
        },
    ] {
        assert!(w.gw.update_account(a.id, patch).await.is_err());
    }
    assert!(
        w.gw.use_local_chatgpt_server("https://evil.example")
            .is_err()
    );
}
