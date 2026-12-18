//! The webhook handler: token, signature, replay, size cap, admission.

use super::*;
use aai_automation::webhook::sign;

const SECRET: &str = "whsec_test_0123456789";

fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

async fn hook(f: &Fx, secret_ref: Option<&str>) -> (Workflow, String) {
    let mut spec = manual(
        "Hook",
        vec![echo(
            "react",
            json!({"action": "{{ payload.body.action? }}", "event": "{{ payload.headers.x-github-event? }}"}),
        )],
    );
    spec.trigger = Trigger::Webhook {
        token: String::new(),
        secret_ref: secret_ref.map(str::to_string),
    };
    let wf = f.create(spec).await;
    let Trigger::Webhook { token, .. } = wf.spec.trigger.clone() else {
        panic!()
    };
    (wf, token)
}

fn signed_fx() -> Parts {
    let parts = Parts::new();
    parts
        .secrets
        .map
        .lock()
        .unwrap()
        .insert("github-hook".into(), SECRET.into());
    parts
}

#[tokio::test]
async fn the_token_selects_the_workflow_and_unknown_tokens_learn_nothing() {
    let f = Fx::new().await;
    let (wf, token) = hook(&f, None).await;
    let (other, other_token) = hook(&f, None).await;
    assert_eq!(token.len(), 64);
    assert_ne!(token, other_token);
    let body = br#"{"action": "opened", "issue": {"number": 7}}"#;

    let result = f
        .svc
        .handle_webhook(
            &token,
            &headers(&[
                ("Content-Type", "application/json"),
                ("X-GitHub-Event", "issues"),
                ("Authorization", "Bearer nope"),
            ]),
            body,
        )
        .await
        .unwrap();
    let WebhookResult::Accepted {
        workflow_id,
        run_id,
    } = result.clone()
    else {
        panic!("expected Accepted, got {result:?}")
    };
    assert_eq!(workflow_id, wf.id);
    assert_eq!(result.http_status(), 202);

    let run = f.run(run_id).await;
    assert_eq!(run.trigger.kind, TriggerKind::Webhook);
    assert_eq!(
        run.trigger.payload["body"],
        json!({"action": "opened", "issue": {"number": 7}})
    );
    assert_eq!(
        run.trigger.payload["headers"],
        json!({"content-type": "application/json", "x-github-event": "issues"}),
        "credentials never reach the workflow"
    );
    f.tick().await;
    assert_eq!(
        f.exec.calls()[0].params,
        json!({"action": "opened", "event": "issues"})
    );
    assert!(f.runs_of(&other).await.is_empty());

    // Wrong tokens of every shape: 404, no run, no hint.
    let mut almost = token.clone();
    almost.replace_range(63.., if token.ends_with('0') { "1" } else { "0" });
    for bad in [
        "",
        "nope",
        almost.as_str(),
        &token[..63],
        &format!("{token}0"),
    ] {
        let r = f.svc.handle_webhook(bad, &[], body).await.unwrap();
        assert_eq!(
            (r.clone(), r.http_status()),
            (WebhookResult::NotFound, 404),
            "{bad:?}"
        );
    }
    assert_eq!(f.runs_of(&wf).await.len(), 1);

    // A body that is not JSON is passed through as text.
    let WebhookResult::Accepted { run_id, .. } = f
        .svc
        .handle_webhook(&other_token, &[], b"plain text ping")
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        f.run(run_id).await.trigger.payload["body"],
        "plain text ping"
    );
}

#[tokio::test]
async fn a_configured_secret_makes_the_signature_mandatory() {
    let f = Fx::with(signed_fx()).await;
    let (wf, token) = hook(&f, Some("github-hook")).await;
    let body = br#"{"action":"opened"}"#;
    let good = sign(SECRET, None, body).unwrap();

    let unauthorized = |r: WebhookResult| {
        assert_eq!(r.http_status(), 401, "{r:?}");
        match r {
            WebhookResult::Unauthorized { reason } => reason,
            other => panic!("expected Unauthorized, got {other:?}"),
        }
    };

    // No signature, a signature made with another secret, a signature for another body.
    assert_eq!(
        unauthorized(f.svc.handle_webhook(&token, &[], body).await.unwrap()),
        "the request is not signed"
    );
    let forged = sign("guess", None, body).unwrap();
    assert_eq!(
        unauthorized(
            f.svc
                .handle_webhook(&token, &headers(&[("X-Hub-Signature-256", &forged)]), body)
                .await
                .unwrap()
        ),
        "the signature does not match"
    );
    assert_eq!(
        unauthorized(
            f.svc
                .handle_webhook(
                    &token,
                    &headers(&[("X-Hub-Signature-256", &good)]),
                    br#"{"action":"deleted"}"#
                )
                .await
                .unwrap()
        ),
        "the signature does not match"
    );
    assert_eq!(
        unauthorized(
            f.svc
                .handle_webhook(
                    &token,
                    &headers(&[("X-Hub-Signature-256", "sha256=zzzz")]),
                    body
                )
                .await
                .unwrap()
        ),
        "the signature does not match"
    );
    assert!(
        f.runs_of(&wf).await.is_empty(),
        "nothing unauthenticated got through"
    );

    // The real thing, GitHub style (header names are case-insensitive).
    let r = f
        .svc
        .handle_webhook(
            &token,
            &headers(&[("x-hub-signature-256", &good), ("X-GitHub-Delivery", "d-1")]),
            body,
        )
        .await
        .unwrap();
    assert!(matches!(r, WebhookResult::Accepted { .. }), "{r:?}");

    // The secret is looked up, never stored: if the store loses it, requests are refused.
    f.secrets.map.lock().unwrap().clear();
    assert_eq!(
        unauthorized(
            f.svc
                .handle_webhook(&token, &headers(&[("X-Hub-Signature-256", &good)]), body)
                .await
                .unwrap()
        ),
        "the signing secret for this webhook is not available"
    );
    f.secrets.broken.store(true, Ordering::SeqCst);
    assert_eq!(
        unauthorized(
            f.svc
                .handle_webhook(&token, &headers(&[("X-Hub-Signature-256", &good)]), body)
                .await
                .unwrap()
        ),
        "the signing secret for this webhook is not available"
    );

    let stored = serde_json::to_string(&f.svc.get(wf.id).await.unwrap()).unwrap();
    assert!(
        stored.contains("github-hook") && !stored.contains(SECRET),
        "only the reference is in the definition"
    );
    let (in_db,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM automation_workflows WHERE definition LIKE '%' || ? || '%'",
    )
    .bind(SECRET)
    .fetch_one(f.db.pool())
    .await
    .unwrap();
    assert_eq!(in_db, 0);
}

#[tokio::test]
async fn timestamped_requests_must_be_fresh_and_cannot_be_replayed() {
    let f = Fx::with(signed_fx()).await;
    let (wf, token) = hook(&f, Some("github-hook")).await;
    let body = br#"{"n":1}"#;
    let now = f.now().timestamp();
    let request = |ts: i64, signed_ts: i64| {
        headers(&[
            ("X-AAI-Timestamp", &ts.to_string()),
            (
                "X-AAI-Signature",
                &sign(SECRET, Some(signed_ts), body).unwrap(),
            ),
        ])
    };

    // Fresh and correctly signed.
    let fresh = request(now - 30, now - 30);
    assert!(matches!(
        f.svc.handle_webhook(&token, &fresh, body).await.unwrap(),
        WebhookResult::Accepted { .. }
    ));

    // The very same request again: a replay.
    let replay = f.svc.handle_webhook(&token, &fresh, body).await.unwrap();
    assert_eq!(
        (replay.clone(), replay.http_status()),
        (WebhookResult::Replayed, 409)
    );

    // Too old, and too far in the future.
    for skew in [-301, 301] {
        let r = f
            .svc
            .handle_webhook(&token, &request(now + skew, now + skew), body)
            .await
            .unwrap();
        assert_eq!(
            r,
            WebhookResult::Unauthorized {
                reason: "the request timestamp is too far from the current time".into()
            }
        );
    }
    // An old capture with its timestamp header rewritten to look fresh: the signature covers the timestamp.
    let r = f
        .svc
        .handle_webhook(&token, &request(now, now - 4000), body)
        .await
        .unwrap();
    assert_eq!(
        r,
        WebhookResult::Unauthorized {
            reason: "the signature does not match".into()
        }
    );
    // A timestamped signature with the timestamp header stripped.
    let stripped = headers(&[("X-AAI-Signature", &sign(SECRET, Some(now), body).unwrap())]);
    assert!(matches!(
        f.svc.handle_webhook(&token, &stripped, body).await.unwrap(),
        WebhookResult::Unauthorized { .. }
    ));
    // Garbage in the timestamp header.
    let r = f
        .svc
        .handle_webhook(&token, &headers(&[("X-AAI-Timestamp", "yesterday")]), body)
        .await
        .unwrap();
    assert!(matches!(r, WebhookResult::Unauthorized { .. }));

    // A new request a second later is fine; later the first one is simply stale.
    assert!(matches!(
        f.svc
            .handle_webhook(&token, &request(now + 1, now + 1), body)
            .await
            .unwrap(),
        WebhookResult::Accepted { .. }
    ));
    f.advance(Duration::minutes(10));
    assert!(matches!(
        f.svc.handle_webhook(&token, &fresh, body).await.unwrap(),
        WebhookResult::Unauthorized { .. }
    ));
    assert_eq!(f.runs_of(&wf).await.len(), 2);
}

#[tokio::test]
async fn redeliveries_are_recognised_without_a_timestamp_too() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("automation.db");
    let f = Fx::open(&path, signed_fx()).await;
    let (signed, signed_token) = hook(&f, Some("github-hook")).await;
    let (open, open_token) = hook(&f, None).await;
    let body = br#"{"action":"opened"}"#;
    let sig = sign(SECRET, None, body).unwrap();

    // Signed, GitHub style: the same signed bytes are accepted once, whatever
    // an attacker does to the (unsigned) delivery id.
    assert!(matches!(
        f.svc
            .handle_webhook(
                &signed_token,
                &headers(&[("X-Hub-Signature-256", &sig), ("X-GitHub-Delivery", "d-1")]),
                body
            )
            .await
            .unwrap(),
        WebhookResult::Accepted { .. }
    ));
    let f = f.restart(&path).await;
    assert_eq!(
        f.svc
            .handle_webhook(
                &signed_token,
                &headers(&[("X-Hub-Signature-256", &sig), ("X-GitHub-Delivery", "d-2")]),
                body
            )
            .await
            .unwrap(),
        WebhookResult::Replayed
    );

    // Unsigned with a delivery id: de-duplicated on the id.
    let delivery = headers(&[("X-GitHub-Delivery", "abc")]);
    assert!(matches!(
        f.svc
            .handle_webhook(&open_token, &delivery, body)
            .await
            .unwrap(),
        WebhookResult::Accepted { .. }
    ));
    assert_eq!(
        f.svc
            .handle_webhook(&open_token, &delivery, body)
            .await
            .unwrap(),
        WebhookResult::Replayed
    );
    assert!(matches!(
        f.svc
            .handle_webhook(&open_token, &headers(&[("X-GitHub-Delivery", "abd")]), body)
            .await
            .unwrap(),
        WebhookResult::Accepted { .. }
    ));
    // Unsigned without any id: nothing to recognise a replay by; every request counts.
    assert!(matches!(
        f.svc.handle_webhook(&open_token, &[], body).await.unwrap(),
        WebhookResult::Accepted { .. }
    ));
    assert!(matches!(
        f.svc.handle_webhook(&open_token, &[], body).await.unwrap(),
        WebhookResult::Accepted { .. }
    ));

    assert_eq!(
        (f.runs_of(&signed).await.len(), f.runs_of(&open).await.len()),
        (1, 4)
    );
    f.db.close().await;
}

#[tokio::test]
async fn oversized_bodies_are_refused_before_anything_else() {
    let f = Fx::with_config(|c| c.max_webhook_body_bytes = 1024).await;
    let (wf, token) = hook(&f, None).await;
    let at_limit = vec![b'a'; 1024];
    let over = vec![b'a'; 1025];
    assert!(matches!(
        f.svc.handle_webhook(&token, &[], &at_limit).await.unwrap(),
        WebhookResult::Accepted { .. }
    ));
    let r = f.svc.handle_webhook(&token, &[], &over).await.unwrap();
    assert_eq!(
        (r.clone(), r.http_status()),
        (WebhookResult::PayloadTooLarge { limit: 1024 }, 413)
    );
    // Even with a wrong token: size is checked first, so it costs nothing to refuse.
    assert_eq!(
        f.svc.handle_webhook("wrong", &[], &over).await.unwrap(),
        WebhookResult::PayloadTooLarge { limit: 1024 }
    );
    assert_eq!(f.runs_of(&wf).await.len(), 1);
}

#[tokio::test]
async fn admission_rules_apply_to_webhooks() {
    let f = Fx::new().await;
    let (wf, token) = hook(&f, None).await;

    // Rate cap.
    let mut spec = wf.spec.clone();
    spec.max_runs_per_hour = Some(1);
    f.svc.update(wf.id, spec).await.unwrap();
    assert!(matches!(
        f.svc.handle_webhook(&token, &[], b"{}").await.unwrap(),
        WebhookResult::Accepted { .. }
    ));
    let limited = f.svc.handle_webhook(&token, &[], b"{}").await.unwrap();
    assert_eq!(
        limited,
        WebhookResult::Skipped {
            workflow_id: wf.id,
            reason: SkipReason::RateLimited {
                per: "hour".into(),
                limit: 1
            }
        }
    );
    assert_eq!(limited.http_status(), 429);

    // Emergency stop.
    f.advance(Duration::hours(2));
    f.estop.store(true, Ordering::SeqCst);
    let stopped = f.svc.handle_webhook(&token, &[], b"{}").await.unwrap();
    assert_eq!(
        (stopped.clone(), stopped.http_status()),
        (
            WebhookResult::Skipped {
                workflow_id: wf.id,
                reason: SkipReason::EmergencyStop
            },
            503
        )
    );
    f.estop.store(false, Ordering::SeqCst);

    // A disabled or deleted workflow's URL stops existing.
    f.svc.disable(wf.id).await.unwrap();
    assert_eq!(
        f.svc.handle_webhook(&token, &[], b"{}").await.unwrap(),
        WebhookResult::NotFound
    );
    f.svc.enable(wf.id).await.unwrap();
    assert!(matches!(
        f.svc.handle_webhook(&token, &[], b"{}").await.unwrap(),
        WebhookResult::Accepted { .. }
    ));
    f.svc.delete(wf.id).await.unwrap();
    assert_eq!(
        f.svc.handle_webhook(&token, &[], b"{}").await.unwrap(),
        WebhookResult::NotFound
    );
}
