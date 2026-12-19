//! The capability probe against a fake local OpenAI-compatible server on
//! 127.0.0.1, through the real OpenAI-compatible adapter.

mod common;

use aai_gateway::providers::OpenAiCompatProvider;
use aai_gateway::{ModelProvider, ProviderKind};
use aai_models::{ProbeConfig, Verdict, run_probe};
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use common::Env;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How the fake model behaves.
#[derive(Clone, Copy)]
struct Model {
    calls_tools: bool,
    json: bool,
    /// Prompts longer than this (in chars / 4) lose their start.
    context: usize,
    reports_usage: bool,
}

const CAPABLE: Model = Model {
    calls_tools: true,
    json: true,
    context: 1_000_000,
    reports_usage: true,
};
const WEAK: Model = Model {
    calls_tools: false,
    json: false,
    context: 2500,
    reports_usage: false,
};

struct Fake {
    model: Model,
    requests: AtomicUsize,
}

/// The text after `marker`, up to the first char that `keep` rejects.
fn after(s: &str, marker: &str, keep: fn(char) -> bool) -> Option<String> {
    let i = s.find(marker)? + marker.len();
    Some(s[i..].chars().take_while(|&c| keep(c)).collect())
}

fn reply(content: Value, tool_calls: Option<Value>, usage: Option<(usize, usize)>) -> Value {
    let mut msg = json!({"role": "assistant", "content": content});
    if let Some(c) = tool_calls {
        msg["tool_calls"] = c;
    }
    let mut body = json!({"model": "m", "choices": [{"message": msg, "finish_reason": "stop"}]});
    if let Some((p, c)) = usage {
        body["usage"] = json!({"prompt_tokens": p, "completion_tokens": c});
    }
    body
}

async fn chat(State(fake): State<Arc<Fake>>, Json(body): Json<Value>) -> Json<Value> {
    fake.requests.fetch_add(1, Ordering::SeqCst);
    let m = fake.model;
    let messages = body["messages"].as_array().cloned().unwrap_or_default();
    let last = messages.last().cloned().unwrap_or_default();
    let user = messages
        .iter()
        .rev()
        .filter(|x| x["role"] == "user")
        .find_map(|x| x["content"].as_str())
        .unwrap_or_default()
        .to_string();
    let prompt_tokens = user.len() / 4;
    let usage = |c| m.reports_usage.then_some((prompt_tokens, c));
    if last["role"] == "tool" {
        let code = after(last["content"].as_str().unwrap_or(""), " is ", |c| {
            c.is_ascii_digit()
        });
        return Json(reply(
            json!(format!("The code is {}.", code.unwrap_or_default())),
            None,
            usage(6),
        ));
    }
    if body.get("tools").is_some() {
        if !m.calls_tools {
            return Json(reply(
                json!("I would look that up for you."),
                None,
                usage(8),
            ));
        }
        let name = after(&user, "name set to \"", |c| c != '"').unwrap_or_default();
        let call = json!([{"id": "call_1", "type": "function",
            "function": {"name": "lookup_code", "arguments": json!({"name": name}).to_string()}}]);
        return Json(reply(Value::Null, Some(call), usage(12)));
    }
    if body.get("response_format").is_some() {
        let text = if m.json {
            r#"{"count": 3, "items": ["apple", "pear", "plum"]}"#
        } else {
            "Here are three fruits: apple, pear and plum."
        };
        return Json(reply(json!(text), None, usage(20)));
    }
    if let Some(code) = after(&user, "Remember this code: ", |c| c.is_ascii_digit()) {
        let answer = if prompt_tokens <= m.context {
            code
        } else {
            "I do not know.".into()
        };
        return Json(reply(json!(answer), None, usage(4)));
    }
    let numbers: Vec<String> = (1..=100).map(|n| n.to_string()).collect();
    Json(reply(json!(numbers.join(" ")), None, usage(190)))
}

async fn serve(model: Model) -> (String, Arc<Fake>) {
    let fake = Arc::new(Fake {
        model,
        requests: AtomicUsize::new(0),
    });
    let app = Router::new()
        .route("/v1/chat/completions", post(chat))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}/v1"), fake)
}

fn provider(base: &str) -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(reqwest::Client::new(), base, None).local(true)
}

#[tokio::test]
async fn a_capable_model_passes_every_check() {
    let (base, fake) = serve(CAPABLE).await;
    let p = provider(&base);
    let checks = run_probe(&p as &dyn ModelProvider, "m", &ProbeConfig::default(), None).await;
    assert_eq!(checks.tools.verdict, Verdict::Passed, "{:?}", checks.tools);
    assert_eq!(checks.structured_output.verdict, Verdict::Passed);
    assert_eq!(checks.context.outcome.verdict, Verdict::Passed);
    assert_eq!(checks.context.bound, 8192);
    assert!(checks.context.passed_tokens.is_some_and(|n| n > 6000));
    assert_eq!(checks.context.failed_at, None);
    assert_eq!(checks.speed.outcome.verdict, Verdict::Passed);
    assert!(checks.speed.tokens_per_sec.is_some_and(|t| t > 0.0));
    assert_eq!(checks.speed.output_tokens, Some(190));
    // 2 tool requests, 1 JSON, 1 speed, 4 context steps.
    assert_eq!(fake.requests.load(Ordering::SeqCst), 8);
}

#[tokio::test]
async fn a_weak_model_fails_and_the_context_check_stops_early() {
    let (base, fake) = serve(WEAK).await;
    let p = provider(&base);
    let cfg = ProbeConfig {
        context_bound: 16_384,
        ..Default::default()
    };
    let checks = run_probe(&p as &dyn ModelProvider, "m", &cfg, None).await;
    assert_eq!(checks.tools.verdict, Verdict::Failed);
    assert!(
        checks.tools.detail.contains("answered in text"),
        "{}",
        checks.tools.detail
    );
    assert_eq!(checks.structured_output.verdict, Verdict::Failed);
    assert_eq!(checks.context.outcome.verdict, Verdict::Failed);
    assert_eq!(checks.context.passed_tokens, Some(2048));
    assert_eq!(checks.context.failed_at, Some(4096));
    // No usage reported: speed is unknown, not invented.
    assert_eq!(checks.speed.outcome.verdict, Verdict::Error);
    assert_eq!(checks.speed.tokens_per_sec, None);
    // 1 tool request, 1 JSON, 1 speed, context 1024 / 2048 / 4096 then stop.
    assert_eq!(fake.requests.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn the_listed_window_caps_the_context_bound() {
    let (base, fake) = serve(CAPABLE).await;
    let p = provider(&base);
    let checks = run_probe(
        &p as &dyn ModelProvider,
        "m",
        &ProbeConfig::default(),
        Some(2048),
    )
    .await;
    assert_eq!(checks.context.bound, 2048);
    assert_eq!(checks.context.outcome.verdict, Verdict::Passed);
    assert_eq!(fake.requests.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn a_server_that_is_down_gives_errors_not_failures() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let p = provider(&format!("http://127.0.0.1:{port}/v1"));
    let checks = run_probe(&p as &dyn ModelProvider, "m", &ProbeConfig::default(), None).await;
    assert_eq!(checks.tools.verdict, Verdict::Error);
    assert_eq!(checks.structured_output.verdict, Verdict::Error);
    assert_eq!(checks.context.outcome.verdict, Verdict::Error);
    assert_eq!(checks.context.passed_tokens, None);
    assert_eq!(checks.speed.outcome.verdict, Verdict::Error);
}

#[tokio::test]
async fn results_are_stored_per_model_and_pruned() {
    let env = Env::new().await;
    let scope = env.account(ProviderKind::Ollama).await;
    let account = scope.account_id().unwrap();
    let (base, _) = serve(WEAK).await;
    let p = provider(&base);
    let checks = run_probe(&p as &dyn ModelProvider, "m", &ProbeConfig::default(), None).await;
    for _ in 0..12 {
        env.store
            .record_probe(account, ProviderKind::Ollama, "qwen3:8b-q4", &checks)
            .await
            .unwrap();
    }
    let other = env
        .store
        .record_probe(account, ProviderKind::Ollama, "qwen3:8b-q8", &checks)
        .await
        .unwrap();
    let latest = env
        .store
        .latest_probe(account, "qwen3:8b-q4")
        .await
        .unwrap()
        .unwrap();
    assert!(latest.failed_tools());
    assert_eq!(latest.checks, checks);
    let all = env.store.latest_probes().await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, other.id);
    let kept: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM model_probes WHERE model_id = 'qwen3:8b-q4'")
            .fetch_one(env.db.pool())
            .await
            .unwrap();
    assert_eq!(kept, aai_models::store::KEEP_PER_MODEL);
    assert!(
        env.store
            .latest_probe(account, "never")
            .await
            .unwrap()
            .is_none()
    );
}
