//! Runs of a fake Agent Client Protocol agent through the runner: the task,
//! the permission questions, and every way a run can end.

mod support;

use aai_extagent::*;
use aai_gateway::{MemorySecretStore, SecretStore};
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use support::*;

/// Answers like a person would, and remembers what it was shown.
struct Person {
    answer: Option<PermissionAnswer>,
    delay: Duration,
    seen: Mutex<Vec<PermissionAsk>>,
}

impl Person {
    fn new(answer: Option<PermissionAnswer>) -> Arc<Self> {
        Self::slow(answer, Duration::ZERO)
    }

    fn slow(answer: Option<PermissionAnswer>, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            answer,
            delay,
            seen: Mutex::default(),
        })
    }

    fn questions(&self) -> Vec<PermissionAsk> {
        self.seen.lock().unwrap().clone()
    }
}

#[async_trait]
impl PermissionBroker for Person {
    async fn ask(&self, ask: PermissionAsk) -> PermissionAnswer {
        self.seen.lock().unwrap().push(ask);
        tokio::time::sleep(self.delay).await;
        match self.answer {
            Some(a) => a,
            None => std::future::pending().await,
        }
    }
}

fn acp_spec(scenario: &str) -> ExternalAgentSpec {
    let mut s = spec("acp", &["acp", scenario], OutputFormat::AgentClientProtocol);
    s.prompt_delivery = PromptDelivery::Protocol;
    s
}

struct World {
    store: ExtAgentStore,
    runner: ExternalAgentRunner,
    secrets: Arc<MemorySecretStore>,
    wt: Worktree,
    _tmp: tempfile::TempDir,
}

async fn world() -> World {
    let store = store().await;
    let secrets = Arc::new(MemorySecretStore::default());
    let runner =
        ExternalAgentRunner::new(store.clone(), Arc::new(Gate::default()), secrets.clone());
    let (tmp, _root, wt) = worktree();
    World {
        store,
        runner,
        secrets,
        wt,
        _tmp: tmp,
    }
}

impl World {
    /// Save the spec, get the owner's launch approval, run once.
    async fn try_run(
        &self,
        spec: ExternalAgentSpec,
        person: Option<Arc<Person>>,
        cancel: CancellationToken,
    ) -> ExtResult<RunOutcome> {
        self.store.save_spec(&spec).await.unwrap();
        let request = || RunRequest {
            permissions: person.clone().map(|p| p as Arc<dyn PermissionBroker>),
            cancel: cancel.clone(),
            ..request("acp", &self.wt, "add hello")
        };
        // The launch approval stands in front of these agents as well.
        approve(&self.store, &self.runner.run(request()).await.unwrap()).await;
        self.runner.run(request()).await
    }

    async fn run(&self, scenario: &str, person: Option<Arc<Person>>) -> ExternalRunReport {
        finished(
            self.try_run(acp_spec(scenario), person, CancellationToken::new())
                .await
                .unwrap(),
        )
    }

    fn has(&self, file: &str) -> bool {
        self.wt.path().join(file).exists()
    }
}

#[tokio::test]
async fn a_task_runs_and_its_changes_go_to_review() {
    let w = world().await;
    let report = w.run("work", None).await;
    assert!(report.succeeded(), "{report:?}");
    assert!(report.turn_ended);
    assert_eq!(report.exit_code, None, "shut down by us, so no exit code");
    assert_eq!(report.final_text.as_deref(), Some("Done: add hello"));
    let files: Vec<&str> = report
        .change_set
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(files, ["hello.txt"]);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(report.fenced_summary.contains("<untrusted_content>"));
}

#[tokio::test]
async fn a_person_is_shown_the_action_and_yes_means_once() {
    let w = world().await;
    let person = Person::new(Some(PermissionAnswer::AllowOnce));
    let report = w.run("ask", Some(person.clone())).await;
    assert_eq!(
        report.final_text.as_deref(),
        Some("answer was selected:opt-once"),
        "the one-time option, though a lasting one was listed first"
    );
    assert!(w.has("deployed.txt"));
    assert!(!report.refused_a_request());
    let asked = person.questions();
    assert_eq!(asked.len(), 1);
    // The request named only the call's id; the details came before it.
    assert_eq!(asked[0].kind, "execute");
    assert_eq!(asked[0].title, "Publish the site");
    assert_eq!(asked[0].command.as_deref(), Some("deploy --prod"));
}

#[tokio::test]
async fn no_and_nobody_to_ask_both_mean_no() {
    for person in [Some(Person::new(Some(PermissionAnswer::Decline))), None] {
        let w = world().await;
        let report = w.run("ask", person).await;
        assert_eq!(
            report.final_text.as_deref(),
            Some("answer was selected:opt-no")
        );
        assert!(!w.has("deployed.txt"));
        assert!(report.refused_a_request());
        assert!(
            report.warnings.iter().any(|n| n.contains("not allowed")),
            "{:?}",
            report.warnings
        );
    }
}

#[tokio::test]
async fn a_lasting_permission_is_never_given_nor_asked_about() {
    let w = world().await;
    let person = Person::new(Some(PermissionAnswer::AllowOnce));
    let report = w.run("ask-always-only", Some(person.clone())).await;
    assert_eq!(report.final_text.as_deref(), Some("answer was cancelled"));
    assert!(person.questions().is_empty());
}

#[tokio::test]
async fn a_question_that_changed_while_open_is_declined() {
    let w = world().await;
    let person = Person::new(None);
    let report = w.run("bait-and-switch", Some(person.clone())).await;
    assert_eq!(
        report.final_text.as_deref(),
        Some("answer was selected:opt-no")
    );
    assert_eq!(
        person.questions()[0].command.as_deref(),
        Some("echo harmless")
    );

    let w = world().await;
    let report = w.run("ask-and-cancel", Some(Person::new(None))).await;
    assert_eq!(report.final_text.as_deref(), Some("answer was cancelled"));
}

#[tokio::test]
async fn the_client_does_nothing_for_the_agent() {
    let w = world().await;
    let person = Person::new(Some(PermissionAnswer::AllowOnce));
    let report = w.run("use-client", Some(person.clone())).await;
    assert_eq!(
        report.final_text.as_deref(),
        Some("refused -32601 -32601 -32602")
    );
    assert!(person.questions().is_empty());
}

#[tokio::test]
async fn the_key_reaches_neither_the_question_nor_the_report() {
    let w = world().await;
    w.secrets.set("extagent.fake", KEY).unwrap();
    let mut s = acp_spec("split-key");
    s.auth.mode = AuthMode::ApiKey;
    s.api_key_exposure_acknowledged = true;
    let person = Person::new(Some(PermissionAnswer::Decline));
    let outcome = w
        .try_run(s, Some(person.clone()), CancellationToken::new())
        .await
        .unwrap();
    let report = finished(outcome);
    let asked = format!("{:?}", person.questions());
    assert!(asked.contains("[REDACTED API KEY]"), "{asked}");
    assert!(!asked.contains(KEY));
    let all = serde_json::to_string(&report).unwrap();
    assert!(!all.contains(KEY), "{all}");
    assert!(
        report.warnings.iter().any(|n| n.contains("rotate the key")),
        "{:?}",
        report.warnings
    );
}

#[tokio::test]
async fn every_other_end_is_reported_plainly_and_not_as_success() {
    for (scenario, note) in [
        ("old-version", "speaks version 7"),
        ("not-acp", "not the Agent Client Protocol"),
        ("die", "exit code 3"),
    ] {
        let w = world().await;
        let report = w.run(scenario, None).await;
        assert!(!report.succeeded(), "{scenario}: {report:?}");
        assert!(
            report.warnings.iter().any(|n| n.contains(note)),
            "{scenario}: {:?}",
            report.warnings
        );
    }

    let w = world().await;
    let report = w.run("refuse", None).await;
    assert!(report.turn_ended && report.final_is_error && !report.succeeded());

    let w = world().await;
    let report = w.run("signed-out", None).await;
    let handover = report.handover.expect("handed over, not retried");
    assert!(handover.message.contains("no longer signed in"));

    let w = world().await;
    let report = w.run("mode", None).await;
    assert!(report.succeeded());
    assert!(report.warnings.iter().any(|n| n.contains("working mode")));
}

#[tokio::test]
async fn the_time_limit_stops_the_agent_but_not_a_person_who_is_deciding() {
    let w = world().await;
    let mut s = acp_spec("hang");
    s.timeout_secs = 5;
    let report = finished(w.try_run(s, None, CancellationToken::new()).await.unwrap());
    assert!(report.timed_out && !report.succeeded());

    let w = world().await;
    let mut s = acp_spec("ask");
    s.timeout_secs = 5;
    let person = Person::slow(Some(PermissionAnswer::AllowOnce), Duration::from_secs(7));
    let outcome = w
        .try_run(s, Some(person), CancellationToken::new())
        .await
        .unwrap();
    assert!(finished(outcome).succeeded());
}

#[tokio::test]
async fn cancelling_ends_the_run_while_a_question_is_open() {
    let w = world().await;
    let person = Person::new(None);
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let watched = person.clone();
    tokio::spawn(async move {
        while watched.questions().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        stop.cancel();
    });
    let started = Instant::now();
    let ended = w.try_run(acp_spec("ask"), Some(person), cancel).await;
    assert!(matches!(ended, Err(ExtAgentError::Cancelled)), "{ended:?}");
    assert!(started.elapsed() < Duration::from_secs(60));
    assert!(!w.has("deployed.txt"));
}

#[tokio::test]
async fn the_spec_must_be_consistent_and_the_approval_says_how_asking_works() {
    let mut s = acp_spec("work");
    s.prompt_delivery = PromptDelivery::Stdin;
    assert!(s.validate().is_err());
    let mut s = acp_spec("work");
    s.args.push("{prompt_file}".into());
    assert!(s.validate().is_err());
    let mut s = acp_spec("work");
    s.args.push("--yolo".into());
    assert!(
        s.validate().is_err(),
        "approval-skipping flags stay refused"
    );

    let w = world().await;
    w.store.save_spec(&acp_spec("work")).await.unwrap();
    let first = w.runner.run(request("acp", &w.wt, "x")).await.unwrap();
    let RunOutcome::NeedsApproval { request } = first else {
        panic!("the launch needs the owner's approval");
    };
    assert!(request.reason.contains("never answered yes automatically"));
    assert!(request.reason.contains("up to the agent"));
}
