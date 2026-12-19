//! The local-model probe through AppCore: loopback servers only, results
//! stored per model and handed to staffing. Only a loopback stand-in server
//! is contacted.

use aai_app::AppCore;
use aai_app::model_probe::ProbeRun;
use aai_gateway::{NewAccount, ProbeRefusal, ProviderKind};
use aai_models::{ProbeConfig, Verdict};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const MODELS: &str = r#"{"object":"list","data":[{"id":"tiny-chat"}]}"#;
/// A model that never calls tools, never writes JSON and remembers nothing.
const CHAT: &str = r#"{"model":"tiny-chat","choices":[{"message":{"role":"assistant","content":"Sorry, I am not sure."},"finish_reason":"stop"}],"usage":{"prompt_tokens":50,"completion_tokens":6}}"#;

/// Read one whole HTTP request (headers and a Content-Length body).
async fn read_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = sock.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some(end) = text.find("\r\n\r\n") {
            let len = text[..end]
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            if buf.len() >= end + 4 + len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn serve(chats: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let chats = chats.clone();
            tokio::spawn(async move {
                let req = read_request(&mut sock).await;
                let body = if req.starts_with("POST") {
                    chats.fetch_add(1, Ordering::SeqCst);
                    CHAT
                } else {
                    MODELS
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    format!("http://{addr}/v1")
}

fn account(provider: ProviderKind, base_url: Option<String>, key: Option<&str>) -> NewAccount {
    NewAccount {
        provider,
        display_name: "Probe test".into(),
        base_url,
        api_key: key.map(str::to_string),
        account_group: None,
        priority: None,
        monthly_limit_usd: None,
    }
}

#[tokio::test]
async fn a_local_model_is_probed_stored_and_marked_for_staffing() {
    let core = AppCore::open_in_memory().await.unwrap();
    let chats = Arc::new(AtomicUsize::new(0));
    let url = serve(chats.clone()).await;
    let a = core
        .gateway
        .add_account(account(ProviderKind::Custom, Some(url), None))
        .await
        .unwrap();
    core.discover_and_catalog(a.id).await.unwrap();

    let run = core
        .probe_model(a.id, "tiny-chat", &ProbeConfig::default())
        .await
        .unwrap();
    let ProbeRun::Ran { report } = run else {
        panic!("expected a probe run, got {run:?}");
    };
    assert_eq!(report.checks.tools.verdict, Verdict::Failed);
    assert_eq!(report.checks.structured_output.verdict, Verdict::Failed);
    assert_eq!(report.checks.context.failed_at, Some(1024));
    assert_eq!(report.checks.speed.outcome.verdict, Verdict::Passed);
    // tools 1, JSON 1, speed 1, context 1 (stops at the first failure).
    assert_eq!(chats.load(Ordering::SeqCst), 4);

    let stored = core.probe_results().await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].model_id, "tiny-chat");
    // Staffing sees the result on the pool entry for this account's model.
    let pool = core.connected_pool().await.unwrap();
    let entry = pool
        .entries
        .iter()
        .find(|e| e.connection_id == a.id && e.facts.key.model_id == "tiny-chat")
        .expect("probed model in the connected pool");
    let f = entry.facts.probe.expect("probe facts on the pool entry");
    assert!(entry.facts.failed_probe(|p| p.tools));
    assert_eq!(f.tools, Some(false));
    assert_eq!(f.structured_output, Some(false));
    assert_eq!(f.context_failed_at, Some(1024));

    let unknown = core
        .probe_model(a.id, "not-there", &ProbeConfig::default())
        .await;
    assert!(unknown.is_err());
    assert_eq!(chats.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn cloud_and_remote_accounts_are_never_probed() {
    let core = AppCore::open_in_memory().await.unwrap();
    let chats = Arc::new(AtomicUsize::new(0));
    let url = serve(chats.clone()).await;
    // A cloud provider pointed at the stand-in: still refused, it is billed.
    let cloud = core
        .gateway
        .add_account(account(ProviderKind::OpenAi, Some(url), Some("sk-test")))
        .await
        .unwrap();
    let run = core
        .probe_model(cloud.id, "tiny-chat", &ProbeConfig::default())
        .await
        .unwrap();
    match run {
        ProbeRun::NotRun { refusal, message } => {
            assert!(matches!(refusal, ProbeRefusal::CloudModel { .. }));
            assert!(message.contains("cost money"), "{message}");
        }
        other => panic!("expected not run, got {other:?}"),
    }
    let remote = core
        .gateway
        .add_account(account(
            ProviderKind::Ollama,
            Some("http://192.0.2.10:11434".into()),
            None,
        ))
        .await
        .unwrap();
    let run = core
        .probe_model(remote.id, "tiny-chat", &ProbeConfig::default())
        .await
        .unwrap();
    assert!(matches!(
        run,
        ProbeRun::NotRun {
            refusal: ProbeRefusal::NotLoopback { .. },
            ..
        }
    ));
    assert_eq!(chats.load(Ordering::SeqCst), 0);
    assert!(core.probe_results().await.unwrap().is_empty());
}
