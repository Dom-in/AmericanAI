//! Paired devices in the workforce: their models as run candidates, tasks
//! handed to them and settled through review, and the emergency stop
//! reaching them.
//!
//! Two installations in one process, each with its own database: the
//! owner's (the Bridge hub) and a device (a Bridge node with its own
//! gateway, models and worker side). They talk over the Bridge's in-memory
//! transport; no network port is opened. Providers are scripted mocks; the
//! Bridge, router, gateway, runtime and task engine are the real code.

use aai_bridge::clock::ManualClock;
use aai_bridge::grants::GrantSet;
use aai_bridge::hub::{BridgeHub, HubConfig};
use aai_bridge::identity::{DeviceIdentity, MemoryKeyStore};
use aai_bridge::node::{BridgeNode, NodeConfig};
use aai_bridge::transport::memory;
use aai_core::id::{CompanyId, DeviceId, TaskId};
use aai_core::{Event, EventBus, EventKind};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, OrgService, RoleKind};
use aai_router::Router;
use aai_runtime::{
    AgentIdentity, AgentStatus, Engine, EngineConfig, FailureKind, ModelClient, ModelFailure,
    ModelNeeds, ModelRef, NoTools, Run, StartRun,
};
use aai_storage::Db;
use aai_tasks::{NewTask, TaskService, TaskStatus};
use aai_workforce::*;
use async_trait::async_trait;
use serde_json::{Value, json};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::watch;

async fn eventually<F, Fut>(what: &str, mut condition: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..2500 {
        if condition().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("timed out waiting for: {what}");
}

fn no_retries() -> RetryConfig {
    RetryConfig {
        max_retries: 0,
        base_delay: Duration::ZERO,
        max_delay: Duration::ZERO,
        max_retry_after: Duration::ZERO,
    }
}

async fn mock_account(gw: &Gateway, name: &str, mock: &MockProvider) -> aai_core::id::AccountId {
    let acc = gw
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: name.into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    gw.install_provider(acc.id, Arc::new(mock.clone()));
    gw.discover_models(acc.id).await.unwrap();
    acc.id
}

// ---------------------------------------------------------------------------
// The owner's installation: the hub
// ---------------------------------------------------------------------------

struct Owner {
    db: Db,
    bus: EventBus,
    gw: Gateway,
    hub: BridgeHub,
    clock: ManualClock,
    identity: DeviceIdentity,
    engine: Engine,
    models: BridgeModels,
    tasks: TaskService,
    org: OrgService,
    company: CompanyId,
    stop: Arc<AtomicBool>,
    work: RemoteWork,
    worker: Worker,
}

async fn owner() -> Owner {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let clock = ManualClock::default();
    let identity = DeviceIdentity::load_or_create(&db, &MemoryKeyStore::new(), "owner-pc")
        .await
        .unwrap();
    let hub = BridgeHub::builder(db.clone(), identity.clone())
        .clock(Arc::new(clock.clone()))
        .config(HubConfig {
            request_timeout: Duration::from_secs(5),
            confirm_pairing: false,
            ..HubConfig::default()
        })
        .event_bus(bus.clone())
        .build()
        .await
        .unwrap();
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let router = Router::new(&db, gw.clone(), bus.clone());
    let routed = RoutedModels::new(&db, router).with_retry(no_retries());
    let stop = Arc::new(AtomicBool::new(false));
    let models = BridgeModels::new(Arc::new(routed), hub.clone(), &db)
        .with_emergency_stop(stop.clone())
        .with_call_timeout(Duration::from_secs(10));
    let control = {
        let stop = stop.clone();
        move |_: &Run| {
            stop.load(Ordering::SeqCst)
                .then(|| "emergency stop".to_string())
        }
    };
    let engine = Engine::new(
        &db,
        bus.clone(),
        Arc::new(models.clone()),
        Arc::new(NoTools),
        Arc::new(control),
        EngineConfig::default(),
    );
    let tasks = TaskService::new(db.clone(), bus.clone());
    let org = OrgService::new(db.clone(), bus.clone());
    let company = org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let staff = Arc::new(OrgStaff::new(org.clone()));
    let work = RemoteWork::new(
        hub.clone(),
        tasks.clone(),
        engine.store().clone(),
        staff.clone(),
        &db,
        stop.clone(),
    );
    let dispatcher = Dispatcher::new(tasks.clone(), engine.clone(), staff);
    let worker = Worker::new(
        dispatcher,
        tasks.clone(),
        stop.clone(),
        WorkerConfig {
            max_concurrent: 4,
            interval: Duration::from_millis(10),
            retry_initial: Duration::from_secs(30),
            retry_max: Duration::from_secs(600),
        },
    );
    Owner {
        db,
        bus,
        gw,
        hub,
        clock,
        identity,
        engine,
        models,
        tasks,
        org,
        company,
        stop,
        work,
        worker,
    }
}

impl Owner {
    async fn assigned_task(&self, title: &str, description: &str) -> TaskId {
        let who = self
            .org
            .hire_employee(NewEmployee::new(
                self.company,
                "Riley",
                "Analyst",
                RoleKind::Specialist,
            ))
            .await
            .unwrap()
            .id;
        let mut new = NewTask::new(self.company, title);
        new.description = description.into();
        new.status = Some(TaskStatus::Ready);
        let t = self.tasks.create_task(new).await.unwrap();
        self.tasks.assign(t.id, who).await.unwrap();
        t.id
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.tasks.get_task(task).await.unwrap().status
    }

    /// The task is there and its hand-over is closed, which comes after it.
    async fn wait_status(&self, task: TaskId, status: TaskStatus) {
        eventually(&format!("task {status}"), || async {
            let given = self.work.offloads(task).await.unwrap();
            self.status(task).await == status
                && given.iter().all(|o| o.state != OffloadState::Running)
        })
        .await;
    }

    async fn start(&self, objective: &str, policy: Value) -> aai_core::id::RunId {
        self.engine
            .start(StartRun {
                employee_id: aai_core::id::EmployeeId::new(),
                company_id: None,
                task_id: None,
                objective: objective.into(),
                identity: AgentIdentity {
                    name: "Riley".into(),
                    title: "Analyst".into(),
                    instructions: String::new(),
                },
                needs: ModelNeeds {
                    tools: false,
                    vision: false,
                    task_kind: None,
                    policy,
                },
            })
            .await
            .unwrap()
            .id
    }

    fn emergency_stop(&self, engaged: bool) {
        self.stop.store(engaged, Ordering::SeqCst);
        let kind = if engaged {
            EventKind::EmergencyStop
        } else {
            EventKind::EmergencyResume
        };
        self.bus.publish(Event::new(kind, "test", Value::Null));
    }
}

// ---------------------------------------------------------------------------
// A paired device: a node with its own installation
// ---------------------------------------------------------------------------

/// The device's own model client, gated so a test can hold a run mid-step.
struct GatedModels {
    inner: Arc<dyn ModelClient>,
    open: watch::Sender<bool>,
    calls: AtomicUsize,
}

impl GatedModels {
    fn hold(&self) {
        self.open.send_replace(false);
    }
    fn release(&self) {
        self.open.send_replace(true);
    }
}

#[async_trait]
impl ModelClient for GatedModels {
    async fn select(
        &self,
        needs: &ModelNeeds,
        estimated_tokens: u32,
        exclude: &[ModelRef],
    ) -> Result<ModelRef, ModelFailure> {
        self.inner.select(needs, estimated_tokens, exclude).await
    }

    async fn call(
        &self,
        model: &ModelRef,
        req: &ChatRequest,
        ctx: &CallContext,
    ) -> Result<ChatResponse, ModelFailure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut open = self.open.subscribe();
        if open.wait_for(|o| *o).await.is_err() {
            return Err(ModelFailure::new(
                FailureKind::Transient,
                "gone",
                "gate gone",
            ));
        }
        self.inner.call(model, req, ctx).await
    }
}

struct Device {
    node: BridgeNode,
    identity: DeviceIdentity,
    gw: Gateway,
    mock: MockProvider,
    gate: Arc<GatedModels>,
    stop: Arc<AtomicBool>,
    _db: Db,
}

impl Device {
    fn id(&self) -> DeviceId {
        self.identity.device_id
    }
}

/// A device serving `models` from a local (mock) provider account; with no
/// models it has no account at all.
async fn new_device(name: &str, clock: &ManualClock, models: &[&str]) -> Device {
    let db = Db::open_in_memory().await.unwrap();
    let bus = EventBus::new(4096);
    let identity = DeviceIdentity::load_or_create(&db, &MemoryKeyStore::new(), name)
        .await
        .unwrap();
    let gw = Gateway::new(&db, Arc::new(MemorySecretStore::default()), bus.clone());
    let mock = MockProvider::new(models);
    if !models.is_empty() {
        mock_account(&gw, "Local Ollama", &mock).await;
    }
    let router = Router::new(&db, gw.clone(), bus.clone());
    let routed = RoutedModels::new(&db, router).with_retry(no_retries());
    let gate = Arc::new(GatedModels {
        inner: Arc::new(routed),
        open: watch::channel(true).0,
        calls: AtomicUsize::new(0),
    });
    let stop = Arc::new(AtomicBool::new(false));
    let executor = RemoteTaskExecutor::new(&db, bus, gate.clone(), stop.clone());
    let node = BridgeNode::builder(db.clone(), identity.clone())
        .clock(Arc::new(clock.clone()))
        .config(NodeConfig {
            request_timeout: Duration::from_secs(5),
            confirm_pairing: false,
            ..NodeConfig::default()
        })
        .executor(Arc::new(executor))
        .inference_backend(Arc::new(GatewayInferenceBackend::new(gw.clone())))
        .build()
        .await
        .unwrap();
    Device {
        node,
        identity,
        gw,
        mock,
        gate,
        stop,
        _db: db,
    }
}

fn grants() -> GrantSet {
    GrantSet::default().with_run_tasks().with_serve_inference()
}

async fn pair(owner: &Owner, device: &Device, grants: GrantSet) {
    let ticket = owner
        .hub
        .create_pairing_ticket(grants.clone())
        .await
        .unwrap();
    let (node_side, hub_side) =
        memory::pair(device.identity.public_key, owner.identity.public_key).unwrap();
    let (accepted, paired) = tokio::join!(
        owner.hub.accept(Box::new(hub_side)),
        device.node.pair(Box::new(node_side), &ticket, grants)
    );
    accepted.unwrap();
    paired.unwrap();
    let (hub, id) = (owner.hub.clone(), device.id());
    eventually("device online", || async { hub.is_online(id) }).await;
}

async fn connect(owner: &Owner, device: &Device) {
    let (node_side, hub_side) =
        memory::pair(device.identity.public_key, owner.identity.public_key).unwrap();
    let (accepted, connected) = tokio::join!(
        owner.hub.accept(Box::new(hub_side)),
        device.node.connect(Box::new(node_side))
    );
    accepted.unwrap();
    connected.unwrap();
}

async fn disconnect(owner: &Owner, device: &Device) {
    device.node.disconnect().await;
    let (hub, id) = (owner.hub.clone(), device.id());
    eventually("device offline", || async { !hub.is_online(id) }).await;
}

async fn wait_remote_models(owner: &Owner, n: usize) -> Vec<RemoteModel> {
    let models = owner.models.clone();
    eventually(&format!("{n} remote models"), || async {
        models.remote_models().await.unwrap().len() == n
    })
    .await;
    owner.models.remote_models().await.unwrap()
}

// ---------------------------------------------------------------------------
// 1. Remote models
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_paired_devices_local_model_serves_a_run_labelled_with_the_device() {
    let owner = owner().await;
    let device = new_device("gpu-box", &owner.clock, &["llama-local"]).await;
    device
        .mock
        .push(MockStep::Text("Summary written on the GPU box".into()));
    pair(&owner, &device, grants()).await;

    let listed = wait_remote_models(&owner, 1).await;
    assert_eq!(listed[0].model_id, "llama-local");
    assert_eq!(listed[0].device_id, device.id());
    assert_eq!(listed[0].device_name, "gpu-box");
    assert_eq!(listed[0].account_id, device_account_id(device.id()));
    assert!(is_device_account(listed[0].account_id));
    // Never one of the owner's accounts.
    assert!(owner.gw.accounts().await.unwrap().is_empty());

    // The owner has no account of their own: the device's model is the route.
    let run = owner.start("Summarise the quarter", Value::Null).await;
    let report = owner.engine.run(run).await.unwrap();
    assert_eq!(
        report.run.status,
        AgentStatus::Completed,
        "{:?}",
        report.run.state.status_reason
    );
    assert_eq!(
        report.run.state.result.as_deref(),
        Some("Summary written on the GPU box")
    );
    let used = report.run.state.current_model.unwrap();
    assert_eq!(used.account_id, device_account_id(device.id()));
    assert_eq!(used.provider, "Paired device \"gpu-box\"");
    assert_eq!(used.label(), "Paired device \"gpu-box\" / llama-local");

    // The device's provider saw the conversation and nothing else of the owner's.
    let seen = device.mock.requests();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].model, "llama-local");
    let sent = serde_json::to_string(&seen[0]).unwrap();
    assert!(sent.contains("Summarise the quarter"), "{sent}");
    // Usage is recorded on the device under its own account, not the owner's.
    assert_eq!(device.gw.accounts().await.unwrap().len(), 1);
}

#[tokio::test]
async fn device_models_are_listed_only_while_paired_granted_and_connected() {
    let owner = owner().await;
    let device = new_device("gpu-box", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    let listed = wait_remote_models(&owner, 1).await;
    let model = listed[0].model_ref();

    // Without the serve_inference grant: not listed.
    owner
        .hub
        .set_grants(device.id(), GrantSet::default().with_run_tasks())
        .await
        .unwrap();
    wait_remote_models(&owner, 0).await;
    owner.hub.set_grants(device.id(), grants()).await.unwrap();
    wait_remote_models(&owner, 1).await;

    // Disconnected: not listed, and a call fails over as an unavailable account.
    disconnect(&owner, &device).await;
    wait_remote_models(&owner, 0).await;
    let req = ChatRequest {
        messages: vec![Message::user("hello")],
        ..Default::default()
    };
    let err = owner
        .models
        .call(&model, &req, &CallContext::default())
        .await
        .unwrap_err();
    assert_eq!(err.kind, FailureKind::AccountUnavailable);
    assert_eq!(err.code, "device_offline");
    connect(&owner, &device).await;
    wait_remote_models(&owner, 1).await;

    // Revoked: never listed again, never called.
    owner.hub.revoke_device(device.id()).await.unwrap();
    wait_remote_models(&owner, 0).await;
    let err = owner
        .models
        .call(&model, &req, &CallContext::default())
        .await
        .unwrap_err();
    assert_eq!(err.kind, FailureKind::AccountUnavailable);
    assert_eq!(err.code, "device_revoked");
    let none = owner
        .models
        .select(&ModelNeeds::default(), 10, &[])
        .await
        .unwrap_err();
    assert_eq!(none.kind, FailureKind::NoRoute);
    assert_eq!(device.mock.requests().len(), 0);
}

#[tokio::test]
async fn a_failing_device_model_hands_over_to_the_owners_account_and_ranking_follows_policy() {
    let owner = owner().await;
    let cloud = MockProvider::new(&["cloud-model"]);
    let cloud_id = mock_account(&owner.gw, "Cloud", &cloud).await;
    let device = new_device("gpu-box", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    wait_remote_models(&owner, 1).await;

    // Default policy: the owner's own account first, the device is a fallback.
    let run = owner.start("Plan the launch", Value::Null).await;
    let report = owner.engine.run(run).await.unwrap();
    assert_eq!(report.run.state.current_model.unwrap().account_id, cloud_id);
    assert_eq!(device.mock.requests().len(), 0);

    // Preferred, but its provider is out of quota: the failure keeps its
    // class, the runtime hands over and the owner's account finishes.
    device
        .mock
        .push(MockStep::Fail(ProviderError::QuotaExhausted(
            "monthly cap".into(),
        )));
    cloud.push(MockStep::Text("Launch plan".into()));
    let run = owner
        .start("Plan the launch", json!({ "remote_models": "prefer" }))
        .await;
    let report = owner.engine.run(run).await.unwrap();
    assert_eq!(report.run.status, AgentStatus::Completed);
    assert_eq!(report.switches.len(), 1);
    let (from, to) = &report.switches[0];
    assert_eq!(
        from.as_ref().unwrap().account_id,
        device_account_id(device.id())
    );
    assert_eq!(to.account_id, cloud_id);
    assert!(report.handovers >= 1);
    assert_eq!(device.mock.requests().len(), 1);

    // Listed in the owner's fallback order ahead of the cloud account: it wins.
    let policy = json!({
        "fallback_order": [
            { "account_id": device_account_id(device.id()), "model_id": "llama-local" },
            { "account_id": cloud_id },
        ]
    });
    let chosen = owner
        .models
        .select(
            &ModelNeeds {
                policy: policy.clone(),
                ..Default::default()
            },
            10,
            &[],
        )
        .await
        .unwrap();
    assert_eq!(chosen.account_id, device_account_id(device.id()));

    // Never: not even when nothing else is left.
    let never = ModelNeeds {
        policy: json!({ "remote_models": "never", "only_listed": true, "fallback_order": [{ "account_id": cloud_id }] }),
        ..Default::default()
    };
    let cloud_ref = owner.models.select(&never, 10, &[]).await.unwrap();
    assert_eq!(cloud_ref.account_id, cloud_id);
    let err = owner
        .models
        .select(&never, 10, &[cloud_ref])
        .await
        .unwrap_err();
    assert_eq!(err.kind, FailureKind::NoRoute);
}

// ---------------------------------------------------------------------------
// 2. Tasks handed to a device
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_task_done_on_a_device_goes_to_review_and_is_never_completed_by_it() {
    let owner = owner().await;
    let device = new_device("worker-pc", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    owner.work.clone().spawn();
    let task = owner
        .assigned_task("Draft the onboarding guide", "Two pages, plain language.")
        .await;

    device.gate.hold();
    device
        .mock
        .push(MockStep::Text("Guide drafted: sections A, B, C".into()));
    let offload = owner.work.offload(task, device.id()).await.unwrap();
    assert_eq!(offload.state, OffloadState::Running);
    assert_eq!(offload.device_name, "worker-pc");
    assert_eq!(owner.status(task).await, TaskStatus::InProgress);

    // While the device has it, the local worker leaves it alone.
    let gate = device.gate.clone();
    eventually("device working", || async {
        gate.calls.load(Ordering::SeqCst) == 1
    })
    .await;
    let pass = owner.worker.pass().await.unwrap();
    assert!(!pass.started.contains(&task) && !pass.resumed.contains(&task));
    assert!(
        owner
            .engine
            .store()
            .list_for_task(task)
            .await
            .unwrap()
            .is_empty()
    );

    // The device was told the task and nothing else of the organisation.
    let payload = owner
        .hub
        .task(offload.bridge_task_id)
        .await
        .unwrap()
        .unwrap()
        .payload
        .to_string();
    assert!(payload.contains("Draft the onboarding guide"));
    assert!(payload.contains("Two pages, plain language."));
    assert!(!payload.contains(&task.to_string()));
    assert!(!payload.contains(&owner.company.to_string()));

    device.gate.release();
    owner.wait_status(task, TaskStatus::Reviewing).await;
    let t = owner.tasks.get_task(task).await.unwrap();
    assert_eq!(t.result.unwrap().summary, "Guide drafted: sections A, B, C");
    let history = owner.tasks.status_history(task).await.unwrap();
    assert!(
        history.iter().all(|h| h.to != TaskStatus::Completed),
        "a device result must not complete the task"
    );
    let all = owner.work.offloads(task).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state, OffloadState::Reviewing);
    // The device ran it without tools, on its own model.
    let seen = device.mock.requests();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].tools.is_empty());
}

#[tokio::test]
async fn a_device_that_goes_away_lets_its_lease_expire_and_the_task_comes_back() {
    let owner = owner().await;
    let device = new_device("laptop", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    owner.work.clone().spawn();
    let task = owner.assigned_task("Sort the inbox", "").await;

    device.gate.hold();
    owner.work.offload(task, device.id()).await.unwrap();
    let gate = device.gate.clone();
    eventually("device working", || async {
        gate.calls.load(Ordering::SeqCst) == 1
    })
    .await;

    disconnect(&owner, &device).await;
    // Still within the lease: nothing changes.
    owner.hub.tick().await.unwrap();
    assert_eq!(owner.status(task).await, TaskStatus::InProgress);
    // Past the renewal window and grace: the task comes home.
    owner.clock.advance(Duration::from_secs(60 + 30 + 1));
    owner.hub.tick().await.unwrap();
    owner.wait_status(task, TaskStatus::Assigned).await;
    let all = owner.work.offloads(task).await.unwrap();
    assert_eq!(all[0].state, OffloadState::Returned);
    assert!(
        all[0]
            .detail
            .as_deref()
            .unwrap()
            .contains("stopped answering"),
        "{:?}",
        all[0].detail
    );

    // The device comes back and finishes anyway: its result is fenced off and
    // the task stays with the owner.
    connect(&owner, &device).await;
    device.gate.release();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(owner.status(task).await, TaskStatus::Assigned);
    let node = device.node.clone();
    eventually("device dropped the lease", || async {
        node.held_leases().await.unwrap().is_empty()
    })
    .await;

    // And the local worker can now do it itself (with no account it waits for a model).
    let pass = owner.worker.pass().await.unwrap();
    assert!(pass.started.contains(&task));
}

#[tokio::test]
async fn failures_declines_and_recalls_are_settled_honestly() {
    let owner = owner().await;
    let device = new_device("worker-pc", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    owner.work.clone().spawn();

    // The device's run fails: the task fails, with the device named.
    let failing = owner.assigned_task("Translate the contract", "").await;
    device
        .mock
        .push(MockStep::Fail(ProviderError::InvalidRequest(
            "unsupported language".into(),
        )));
    owner.work.offload(failing, device.id()).await.unwrap();
    owner.wait_status(failing, TaskStatus::Failed).await;
    let offloads = owner.work.offloads(failing).await.unwrap();
    assert_eq!(offloads[0].state, OffloadState::Failed);

    // The owner takes a task back: the device stops, the task is assigned again.
    let recalled = owner.assigned_task("Write release notes", "").await;
    device.gate.hold();
    owner.work.offload(recalled, device.id()).await.unwrap();
    let node = device.node.clone();
    eventually("device holds the lease", || async {
        node.held_leases().await.unwrap().len() == 1
    })
    .await;
    let back = owner.work.recall(recalled).await.unwrap().unwrap();
    assert_eq!(back.state, OffloadState::Recalled);
    assert_eq!(owner.status(recalled).await, TaskStatus::Assigned);
    eventually("device stopped", || async {
        node.held_leases().await.unwrap().is_empty()
    })
    .await;
    device.gate.release();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(owner.status(recalled).await, TaskStatus::Assigned);

    // A device with no model declines; the task comes straight back.
    let bare = new_device("bare-pc", &owner.clock, &[]).await;
    pair(&owner, &bare, grants()).await;
    let declined = owner.assigned_task("Summarise the meeting", "").await;
    owner.work.offload(declined, bare.id()).await.unwrap();
    owner.wait_status(declined, TaskStatus::Assigned).await;
    let offloads = owner.work.offloads(declined).await.unwrap();
    assert_eq!(offloads[0].state, OffloadState::Returned);
    assert!(
        offloads[0].detail.as_deref().unwrap().contains("declined"),
        "{:?}",
        offloads[0].detail
    );

    // Refusals: a task that is not assigned, a device without run_tasks, a
    // task already with a device.
    let reviewing = owner.work.offload(failing, device.id()).await.unwrap_err();
    assert!(
        matches!(reviewing, aai_core::CoreError::Conflict(_)),
        "{reviewing}"
    );
    let viewer = new_device("viewer", &owner.clock, &["llama-local"]).await;
    pair(&owner, &viewer, GrantSet::default().with_serve_inference()).await;
    let t = owner.assigned_task("Count the chairs", "").await;
    let refused = owner.work.offload(t, viewer.id()).await.unwrap_err();
    assert!(
        matches!(refused, aai_core::CoreError::PermissionDenied(_)),
        "{refused}"
    );
    assert_eq!(owner.status(t).await, TaskStatus::Assigned);
    device.gate.hold();
    owner.work.offload(t, device.id()).await.unwrap();
    let twice = owner.work.offload(t, device.id()).await.unwrap_err();
    assert!(matches!(twice, aai_core::CoreError::Conflict(_)), "{twice}");
    device.gate.release();
}

#[tokio::test]
async fn reconcile_settles_what_happened_while_events_were_not_watched() {
    let owner = owner().await;
    let device = new_device("worker-pc", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    // No event loop: as after a restart.
    let task = owner.assigned_task("Check the figures", "").await;
    device.mock.push(MockStep::Text("Figures check out".into()));
    let offload = owner.work.offload(task, device.id()).await.unwrap();
    let hub = owner.hub.clone();
    eventually("bridge task finished", || async {
        hub.task(offload.bridge_task_id)
            .await
            .unwrap()
            .unwrap()
            .outcome
            .is_some()
    })
    .await;
    assert_eq!(owner.status(task).await, TaskStatus::InProgress);
    assert_eq!(owner.work.reconcile().await.unwrap(), 1);
    assert_eq!(owner.status(task).await, TaskStatus::Reviewing);
    assert_eq!(owner.work.reconcile().await.unwrap(), 0);
    assert!(owner.work.running().await.unwrap().is_empty());
}

/// A hand-over is closed only after its task moved, and one that was cut short
/// between the two is closed at the next start.
#[tokio::test]
async fn a_hand_over_never_ends_before_its_task_moved() {
    let owner = owner().await;
    let device = new_device("worker-pc", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    sqlx::query(
        "CREATE TRIGGER task_first BEFORE UPDATE OF state ON bridge_offloads
         WHEN (SELECT status FROM tasks WHERE id = NEW.task_id) = 'in_progress'
         BEGIN SELECT RAISE(ABORT, 'closed before its task moved'); END",
    )
    .execute(owner.db.pool())
    .await
    .unwrap();

    // Taken back.
    let task = owner.assigned_task("Write release notes", "").await;
    device.gate.hold();
    owner.work.offload(task, device.id()).await.unwrap();
    let back = owner.work.recall(task).await.unwrap().unwrap();
    assert_eq!(back.state, OffloadState::Recalled);
    assert_eq!(owner.status(task).await, TaskStatus::Assigned);
    device.gate.release();

    // The app ended after the task moved: the hand-over is still open.
    device.gate.hold();
    let offload = owner.work.offload(task, device.id()).await.unwrap();
    owner.hub.cancel_task(offload.bridge_task_id).await.unwrap();
    let home = aai_tasks::Transition::to(TaskStatus::Assigned);
    owner.tasks.transition(task, home).await.unwrap();
    assert_eq!(owner.work.running().await.unwrap().len(), 1);
    assert_eq!(owner.work.reconcile().await.unwrap(), 1);
    let last = owner.work.offloads(task).await.unwrap().pop().unwrap();
    assert_eq!(last.state, OffloadState::Returned);
    assert_eq!(owner.status(task).await, TaskStatus::Assigned);

    // It ended before the task moved: the next start brings it home.
    let offload = owner.work.offload(task, device.id()).await.unwrap();
    owner.hub.cancel_task(offload.bridge_task_id).await.unwrap();
    assert_eq!(owner.status(task).await, TaskStatus::InProgress);
    assert_eq!(owner.work.reconcile().await.unwrap(), 1);
    assert_eq!(owner.status(task).await, TaskStatus::Assigned);
    device.gate.release();

    // Done.
    device.mock.push(MockStep::Text("Notes are ready".into()));
    let offload = owner.work.offload(task, device.id()).await.unwrap();
    let hub = owner.hub.clone();
    eventually("bridge task finished", || async {
        let there = hub.task(offload.bridge_task_id).await.unwrap();
        there.unwrap().outcome.is_some()
    })
    .await;
    assert_eq!(owner.work.reconcile().await.unwrap(), 1);
    assert_eq!(owner.status(task).await, TaskStatus::Reviewing);
    let last = owner.work.offloads(task).await.unwrap().pop().unwrap();
    assert_eq!(last.state, OffloadState::Reviewing);
}

// ---------------------------------------------------------------------------
// 3. The emergency stop
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_emergency_stop_reaches_devices_returns_their_tasks_and_blocks_new_dispatch() {
    let owner = owner().await;
    let device = new_device("worker-pc", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    wait_remote_models(&owner, 1).await;
    owner.work.clone().spawn();
    follow_emergency_stop(owner.hub.clone(), &owner.bus, owner.stop.clone());
    let task = owner.assigned_task("Prepare the board pack", "").await;

    device.gate.hold();
    owner.work.offload(task, device.id()).await.unwrap();
    let node = device.node.clone();
    eventually("device holds the lease", || async {
        node.held_leases().await.unwrap().len() == 1
    })
    .await;

    owner.emergency_stop(true);
    let hub = owner.hub.clone();
    eventually("hub halted", || async { hub.is_halted() }).await;
    // The device stopped its work and holds nothing for the owner any more.
    eventually("device stopped", || async {
        node.held_leases().await.unwrap().is_empty()
    })
    .await;
    // The task is back home, assigned; the stop keeps the local worker idle too.
    owner.wait_status(task, TaskStatus::Assigned).await;
    assert_eq!(
        owner.work.offloads(task).await.unwrap()[0].state,
        OffloadState::Returned
    );
    assert!(owner.worker.pass().await.unwrap().emergency_stopped);

    // Nothing new goes out: no task, no model request.
    let refused = owner.work.offload(task, device.id()).await.unwrap_err();
    assert!(matches!(refused, aai_core::CoreError::PermissionDenied(_)));
    assert!(owner.models.remote_models().await.unwrap().is_empty());
    let model = ModelRef {
        account_id: device_account_id(device.id()),
        model_id: "llama-local".into(),
        provider: "Paired device \"worker-pc\"".into(),
        context_window: None,
    };
    let err = owner
        .models
        .call(
            &model,
            &ChatRequest {
                messages: vec![Message::user("hi")],
                ..Default::default()
            },
            &CallContext::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, "emergency_stop");
    device.gate.release();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(owner.status(task).await, TaskStatus::Assigned);
    assert!(device.mock.requests().is_empty());

    // Released: the device can be used again.
    owner.emergency_stop(false);
    eventually("hub resumed", || async { !hub.is_halted() }).await;
    wait_remote_models(&owner, 1).await;
    device.mock.push(MockStep::Text("Board pack ready".into()));
    owner.work.offload(task, device.id()).await.unwrap();
    owner.wait_status(task, TaskStatus::Reviewing).await;
}

#[tokio::test]
async fn the_hub_is_halted_at_startup_when_the_stop_was_left_engaged() {
    let owner = owner().await;
    owner.stop.store(true, Ordering::SeqCst);
    follow_emergency_stop(owner.hub.clone(), &owner.bus, owner.stop.clone());
    let hub = owner.hub.clone();
    eventually("hub halted", || async { hub.is_halted() }).await;
    assert!(sync_bridge_halt(&owner.hub, false).await.unwrap().is_none());
    assert!(!owner.hub.is_halted());
    let report = sync_bridge_halt(&owner.hub, true).await.unwrap().unwrap();
    assert_eq!(report.leases_revoked, 0);
    let _ = owner.db.clone();
}

#[tokio::test]
async fn a_device_stops_its_own_work_under_its_own_emergency_stop() {
    let owner = owner().await;
    let device = new_device("worker-pc", &owner.clock, &["llama-local"]).await;
    pair(&owner, &device, grants()).await;
    owner.work.clone().spawn();

    // Engaged on the device: it declines, the task comes back.
    device.stop.store(true, Ordering::SeqCst);
    let task = owner.assigned_task("File the expenses", "").await;
    owner.work.offload(task, device.id()).await.unwrap();
    owner.wait_status(task, TaskStatus::Assigned).await;
    assert!(device.mock.requests().is_empty());
    device.stop.store(false, Ordering::SeqCst);
}
