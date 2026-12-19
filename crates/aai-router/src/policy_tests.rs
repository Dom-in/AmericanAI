use super::*;
use aai_gateway::{ChatRequest, Message};
use aai_storage::Db;

fn request() -> RoutingRequest {
    RoutingRequest::new(
        ChatRequest {
            messages: vec![Message::user("hi")],
            ..Default::default()
        },
        "chat",
    )
}

#[test]
fn presets_compile_to_objective_and_preferences() {
    let ids: Vec<String> = RoutingPolicy::presets().into_iter().map(|p| p.id).collect();
    assert_eq!(
        ids,
        vec![
            "balanced",
            "local_only",
            "cheapest_capable",
            "best_available",
            "fastest"
        ]
    );
    assert!(
        RoutingPolicy::presets()
            .iter()
            .all(|p| p.builtin && p.validate().is_ok())
    );

    let local = RoutingPolicy::preset(RoutingPolicy::LOCAL_ONLY)
        .unwrap()
        .apply(request());
    assert!(local.preferences.local_only);
    assert_eq!(
        RoutingPolicy::preset(RoutingPolicy::CHEAPEST_CAPABLE)
            .unwrap()
            .apply(request())
            .objective,
        Objective::Cheapest
    );
    assert_eq!(
        RoutingPolicy::preset(RoutingPolicy::BEST_AVAILABLE)
            .unwrap()
            .apply(request())
            .objective,
        Objective::Best
    );
}

#[test]
fn applying_a_policy_keeps_the_requests_own_restrictions() {
    let mut req = request();
    req.preferences.excluded_models = vec!["m".into()];
    req.preferences.pinned_model = Some("mine".into());
    let policy = RoutingPolicy::custom(
        "p",
        "P",
        Objective::Cheapest,
        ModelPreferences {
            max_cost_per_request_usd: Some(0.1),
            pinned_model: Some("theirs".into()),
            ..Default::default()
        },
    );
    let applied = policy.apply(req);
    assert_eq!(applied.preferences.excluded_models, vec!["m".to_string()]);
    assert_eq!(applied.preferences.max_cost_per_request_usd, Some(0.1));
    assert_eq!(applied.preferences.pinned_model.as_deref(), Some("mine"));
}

#[tokio::test]
async fn custom_policies_persist_and_presets_are_protected() {
    let db = Db::open_in_memory().await.unwrap();
    let store = PolicyStore::new(db.settings());
    assert_eq!(store.list().await.unwrap().len(), 5);

    let frugal = RoutingPolicy::custom(
        "frugal-eu",
        " Frugal ",
        Objective::Cheapest,
        ModelPreferences {
            max_cost_per_request_usd: Some(0.02),
            ..Default::default()
        },
    );
    let saved = store
        .save(RoutingPolicy {
            builtin: true,
            ..frugal.clone()
        })
        .await
        .unwrap();
    assert!(!saved.builtin, "a saved policy is never marked built-in");
    assert_eq!(saved.name, "Frugal");

    // A second store over the same database sees it: it is persisted, not cached.
    let again = PolicyStore::new(db.settings());
    assert_eq!(again.get("frugal-eu").await.unwrap(), saved);
    assert_eq!(again.list().await.unwrap().len(), 6);

    // Saving again replaces rather than duplicates.
    store
        .save(RoutingPolicy {
            objective: Objective::Fastest,
            ..frugal.clone()
        })
        .await
        .unwrap();
    assert_eq!(store.list().await.unwrap().len(), 6);
    assert_eq!(
        store.get("frugal-eu").await.unwrap().objective,
        Objective::Fastest
    );

    assert!(matches!(
        store
            .save(RoutingPolicy {
                id: "balanced".into(),
                ..frugal.clone()
            })
            .await,
        Err(RouterError::InvalidPolicy(_))
    ));
    assert!(matches!(
        store
            .save(RoutingPolicy {
                id: "Bad Id".into(),
                ..frugal.clone()
            })
            .await,
        Err(RouterError::InvalidPolicy(_))
    ));
    assert!(matches!(
        store
            .save(RoutingPolicy {
                name: "  ".into(),
                ..frugal.clone()
            })
            .await,
        Err(RouterError::InvalidPolicy(_))
    ));
    assert!(matches!(
        store.delete("balanced").await,
        Err(RouterError::InvalidPolicy(_))
    ));
    assert!(matches!(
        store.delete("nope").await,
        Err(RouterError::PolicyNotFound(_))
    ));
    assert!(matches!(
        store.get("nope").await,
        Err(RouterError::PolicyNotFound(_))
    ));

    store.delete("frugal-eu").await.unwrap();
    assert_eq!(store.list().await.unwrap().len(), 5);
    assert_eq!(
        store.get(RoutingPolicy::LOCAL_ONLY).await.unwrap().id,
        "local_only"
    );
}

#[test]
fn policies_roundtrip_through_json() {
    let p = RoutingPolicy::custom(
        "p1",
        "P",
        Objective::Best,
        ModelPreferences {
            local_only: true,
            ..Default::default()
        },
    );
    let json = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<RoutingPolicy>(&json).unwrap(), p);
    // Older or hand-written JSON with missing fields still loads.
    let minimal: RoutingPolicy = serde_json::from_str(r#"{"id":"x","name":"X"}"#).unwrap();
    assert_eq!(minimal.objective, Objective::Balanced);
}
