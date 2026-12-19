//! Owner event hooks through the application: created from the "On event"
//! form, fired by owner events, posting a webhook to a loopback stand-in,
//! and refused when they would leave their company or the rules.

use aai_app::AppCore;
use aai_app::automations::{HookAction, HookSpec, OwnerEvent};
use aai_automation::{RunStatus, Signal, WorkflowRunId};
use aai_comms::NotificationFilter;
use aai_core::id::CompanyId;
use aai_core::{CoreError, Event, EventKind};
use aai_org::NewCompany;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct World {
    core: AppCore,
    company: CompanyId,
    owner: aai_security::Actor,
    _dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    World {
        core,
        company,
        owner: session.actor(),
        _dir: dir,
    }
}

async fn wait_for(core: &AppCore, run: WorkflowRunId, status: RunStatus) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let now = core.automation_run(run).await.unwrap().run;
        if now.status == status {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "run stayed {:?} (error: {:?}), expected {status:?}",
            now.status,
            now.error
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// One request as the stand-in saw it: header lines and body.
type Seen = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

async fn webhook_stand_in() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = sock.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).to_string();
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
                            let head = text[..end].to_string();
                            log.lock().unwrap().push((head, buf[end + 4..].to_vec()));
                            break;
                        }
                    }
                }
                let _ = sock
                    .write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n")
                    .await;
                let _ = sock.shutdown().await;
            });
        }
    });
    (format!("http://127.0.0.1:{}/hook", addr.port()), seen)
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

#[tokio::test]
async fn a_task_done_hook_notifies_the_owner() {
    let w = world().await;
    let handle = w.core.start_automation().await.unwrap();
    let wf = w
        .core
        .automation_create_hook(
            &w.owner,
            &HookSpec {
                name: "Done ping".into(),
                company: Some(w.company),
                event: OwnerEvent::TaskDone,
                action: HookAction::Notify {
                    title: "Finished: {{ trigger.event.summary }}".into(),
                    body: None,
                },
                max_runs_per_hour: None,
            },
        )
        .await
        .unwrap();
    assert!(!wf.spec.enabled);
    let list = w.core.automations_list(None).await.unwrap();
    assert_eq!(list[0].trigger, "When a task is done");
    assert!(list[0].availability.unavailable.is_empty());
    w.core
        .automation_set_enabled(&w.owner, wf.id, true)
        .await
        .unwrap();
    w.core.bus.publish(Event::new(
        EventKind::TaskStatusChanged,
        "Task \"Ship it\" moved from testing to completed",
        json!({"to": "completed", "from": "testing"}),
    ));
    let run = loop {
        let runs = w.core.automation_runs(Some(wf.id), 5).await.unwrap();
        if let Some(r) = runs.first() {
            break r.run.id;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    wait_for(&w.core, run, RunStatus::Succeeded).await;
    let notes = w
        .core
        .notifications
        .list(&NotificationFilter::default())
        .await
        .unwrap();
    assert!(
        notes
            .iter()
            .any(|n| n.title.starts_with("Finished: Task \"Ship it\"")),
        "{:?}",
        notes.iter().map(|n| &n.title).collect::<Vec<_>>()
    );
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_ci_failed_hook_posts_a_signed_webhook_with_ids_only() {
    let w = world().await;
    let handle = w.core.start_automation().await.unwrap();
    w.core.secrets.set("automation.hook.ci", "s3cret").unwrap();
    let (url, seen) = webhook_stand_in().await;
    let wf = w
        .core
        .automation_create_hook(
            &w.owner,
            &HookSpec {
                name: "CI to chat".into(),
                company: None,
                event: OwnerEvent::CiFailed,
                action: HookAction::PostWebhook {
                    url,
                    secret_ref: Some("automation.hook.ci".into()),
                },
                max_runs_per_hour: Some(2),
            },
        )
        .await
        .unwrap();
    w.core
        .automation_set_enabled(&w.owner, wf.id, true)
        .await
        .unwrap();
    let d = w
        .core
        .automation
        .on_signal(&Signal::new(
            "ci.failed",
            json!({"repo_id": "r-1", "title": "private build notes"}),
        ))
        .await
        .unwrap();
    let (_, run) = d.started[0];
    wait_for(&w.core, run, RunStatus::Succeeded).await;
    let (head, body) = seen.lock().unwrap()[0].clone();
    let v: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(v["ids"], json!({"repo_id": "r-1"}));
    assert_eq!(v["automation"]["name"], "CI to chat");
    assert!(!String::from_utf8_lossy(&body).contains("private build notes"));
    let ts: i64 = header(&head, "x-americanai-timestamp")
        .unwrap()
        .parse()
        .unwrap();
    let sig = header(&head, "x-americanai-signature").unwrap();
    assert!(aai_automation::webhook::verify(
        "s3cret",
        Some(ts),
        &body,
        sig
    ));
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn hooks_that_break_the_rules_are_refused() {
    let w = world().await;
    let other = w
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    let target = w
        .core
        .automation_create_hook(
            &w.owner,
            &HookSpec {
                name: "In other".into(),
                company: Some(other),
                event: OwnerEvent::PrOpened,
                action: HookAction::Notify {
                    title: "PR".into(),
                    body: None,
                },
                max_runs_per_hour: None,
            },
        )
        .await
        .unwrap();
    let base = |action| HookSpec {
        name: "Bad".into(),
        company: Some(w.company),
        event: OwnerEvent::RunNeedsAttention,
        action,
        max_runs_per_hour: None,
    };
    // Starting another company's automation.
    let cross = base(HookAction::StartAutomation {
        workflow_id: target.id,
    });
    assert!(matches!(
        w.core.automation_create_hook(&w.owner, &cross).await,
        Err(CoreError::Invalid(_))
    ));
    // Plain http to another machine.
    let http = base(HookAction::PostWebhook {
        url: "http://example.test/hook".into(),
        secret_ref: None,
    });
    assert!(matches!(
        w.core.automation_create_hook(&w.owner, &http).await,
        Err(CoreError::Invalid(_))
    ));
    // Not a person.
    let fine = base(HookAction::Notify {
        title: "ok".into(),
        body: None,
    });
    assert!(
        w.core
            .automation_create_hook(&aai_security::Actor::System, &fine)
            .await
            .is_err()
    );
    assert_eq!(w.core.automations_list(None).await.unwrap().len(), 1);
}
