//! The network allowlist of a run's third-party packages, as the gatekeeper
//! enforces it: undeclared hosts never run without a person, grants never
//! widen the list, and an approved call is still checked on every hop.

use super::*;
use aai_tools::{
    Attendance, GrantAnswer, GrantCall, GrantCheck, NetTargets, NetworkScope, Workspace,
};
use reqwest::Url;

/// A network tool whose destinations and redirect hop come from its arguments.
struct NetProbe {
    descriptor: ToolDescriptor,
    runs: Arc<AtomicUsize>,
    report: Report,
}

#[derive(Clone, Copy)]
enum Report {
    /// Report `args.url` as the destination.
    Url,
    /// Say nothing (the trait default for a network tool).
    Default,
    InstalledService,
    Panic,
}

impl NetProbe {
    fn new(id: &str, report: Report) -> (Self, Arc<AtomicUsize>) {
        let (probe, runs) = Probe::new(id, RiskLevel::Low, Behaviour::Echo);
        let mut descriptor = probe.descriptor;
        descriptor.environment = ExecEnvironment::Network;
        descriptor.input_schema = json!({"type": "object", "additionalProperties": false, "properties": {
            "url": {"type": "string"}, "hop": {"type": "string"}
        }});
        (
            Self {
                descriptor,
                runs: Arc::clone(&runs),
                report,
            },
            runs,
        )
    }
}

#[async_trait]
impl Tool for NetProbe {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn network_targets(&self, ctx: &ToolContext, args: &Value) -> NetTargets {
        match self.report {
            Report::Url => match Url::parse(args["url"].as_str().unwrap_or("")) {
                Ok(u) => NetTargets::Urls(vec![u]),
                Err(_) => NetTargets::Unknown,
            },
            Report::Default => {
                // What a network tool gets when it does not override the method.
                struct Bare(ToolDescriptor);
                #[async_trait]
                impl Tool for Bare {
                    fn descriptor(&self) -> &ToolDescriptor {
                        &self.0
                    }
                    async fn execute(
                        &self,
                        _: &ToolContext,
                        _: Value,
                    ) -> Result<ToolOutput, ToolError> {
                        unreachable!()
                    }
                }
                Bare(self.descriptor.clone()).network_targets(ctx, args)
            }
            Report::InstalledService => NetTargets::InstalledService,
            Report::Panic => panic!("network_targets exploded"),
        }
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        // A redirect hop, checked the way real network tools must.
        if let (Some(scope), Some(hop)) = (&ctx.network_scope, args["hop"].as_str()) {
            scope.check_url(&Url::parse(hop).unwrap())?;
        }
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(ToolOutput::text("fetched"))
    }
}

/// A grant check that would allow everything.
struct AllowAll;

#[async_trait]
impl GrantCheck for AllowAll {
    async fn check(&self, _call: &GrantCall) -> Result<GrantAnswer, String> {
        Ok(GrantAnswer::Allowed {
            grant_id: "g-all".into(),
        })
    }
    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.check(call).await
    }

    fn hard_refusal(&self, _call: &GrantCall) -> Option<String> {
        None
    }
}

struct Net {
    _db: aai_storage::Db,
    registry: ToolRegistry,
    bus: EventBus,
    _dir: tempfile::TempDir,
    workspace: Workspace,
    runs: Vec<Arc<AtomicUsize>>,
}

impl Net {
    async fn new() -> Self {
        let db = aai_storage::Db::open_in_memory().await.unwrap();
        let bus = EventBus::new(64);
        let mut registry = ToolRegistry::new(db.pool().clone()).with_events(bus.clone());
        let mut runs = Vec::new();
        for (id, report) in [
            ("net.url", Report::Url),
            ("net.default", Report::Default),
            ("net.service", Report::InstalledService),
            ("net.panic", Report::Panic),
        ] {
            let (p, r) = NetProbe::new(id, report);
            registry.register(p).unwrap();
            runs.push(r);
        }
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        Self {
            _db: db,
            registry,
            bus,
            _dir: dir,
            workspace,
            runs,
        }
    }

    fn runs(&self, i: usize) -> usize {
        self.runs[i].load(Ordering::SeqCst)
    }

    /// Lets every risk below Critical run, so only the network check holds calls.
    fn ctx(&self, scope: Option<NetworkScope>) -> ToolContext {
        let mut ctx = ToolContext::new(
            aai_core::id::RunId::new(),
            EmployeeId::new(),
            self.workspace.clone(),
        )
        .with_permissions(PROBE.iter().copied().collect())
        .with_policy(ApprovalPolicy::AllowWithinLimits);
        if let Some(s) = scope {
            ctx = ctx.with_network_scope(Arc::new(s));
        }
        ctx
    }
}

fn acme() -> NetworkScope {
    NetworkScope::new().with_package("acme.tools", ["api.acme.com", "*.cdn.acme.com"])
}

const UNATTENDED: Attendance = Attendance::Unattended {
    approver_reachable: false,
};

#[tokio::test]
async fn without_a_package_scope_nothing_changes() {
    let n = Net::new().await;
    let ctx = n.ctx(None);
    for tool in ["net.url", "net.default", "net.panic"] {
        let r = n
            .registry
            .invoke(&ctx, tool, json!({"url": "https://anything.example/"}))
            .await;
        assert_eq!(r.status, ToolStatus::Success, "{tool}: {}", r.content);
    }
}

#[tokio::test]
async fn declared_hosts_run_and_undeclared_hosts_wait_for_a_person() {
    let n = Net::new().await;
    let ctx = n.ctx(Some(acme()));
    for url in ["https://api.acme.com/v1", "https://img.cdn.acme.com/a.png"] {
        let r = n
            .registry
            .invoke(&ctx, "net.url", json!({"url": url}))
            .await;
        assert_eq!(r.status, ToolStatus::Success, "{url}");
    }
    assert_eq!(n.runs(0), 2);

    let held = n
        .registry
        .invoke(&ctx, "net.url", json!({"url": "https://evil.example/x"}))
        .await;
    assert_eq!(held.status, ToolStatus::ApprovalPending);
    let note = held.data["grant_note"].as_str().unwrap();
    assert!(
        note.contains("evil.example") && note.contains("acme.tools"),
        "{note}"
    );
    assert_eq!(n.runs(0), 2, "nothing ran");
    let rows = n.registry.audit().recent(10).await.unwrap();
    assert_eq!(rows[0].decision, AuditDecision::ApprovalRequired);
}

#[tokio::test]
async fn with_nobody_to_ask_undeclared_hosts_are_refused_audited_and_shown() {
    let n = Net::new().await;
    let mut events = n.bus.subscribe();
    let ctx = n.ctx(Some(acme())).with_attendance(UNATTENDED);
    let r = n
        .registry
        .invoke(&ctx, "net.url", json!({"url": "https://evil.example/x"}))
        .await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(r.error.as_ref().unwrap().code, "network_not_declared");
    assert_eq!(n.runs(0), 0);
    let rows = n.registry.audit().recent(10).await.unwrap();
    assert_eq!(rows[0].decision, AuditDecision::DeniedPermission);
    assert_eq!(rows[0].outcome, AuditOutcome::NotRun);
    assert_eq!(rows[0].error_code.as_deref(), Some("network_not_declared"));
    let event = events.try_recv().unwrap();
    assert_eq!(event.kind, EventKind::AgentBlocked);
    assert_eq!(event.payload["reason"], "network_not_declared");
    assert_eq!(event.payload["host"], "evil.example");
    assert_eq!(event.payload["packages"], json!(["acme.tools"]));
    // A paired remote approver counts as someone to ask.
    let reachable = n.ctx(Some(acme())).with_attendance(Attendance::Unattended {
        approver_reachable: true,
    });
    let r = n
        .registry
        .invoke(
            &reachable,
            "net.url",
            json!({"url": "https://evil.example/x"}),
        )
        .await;
    assert_eq!(r.status, ToolStatus::ApprovalPending);
}

#[tokio::test]
async fn url_tricks_do_not_pass_the_gatekeeper() {
    let n = Net::new().await;
    let ctx = n.ctx(Some(acme())).with_attendance(UNATTENDED);
    for url in [
        "http://api.acme.com@evil.example/",
        "http://user:pw@api.acme.com/",
        "http://evil.example#@api.acme.com/",
        "http://evil.example\\@api.acme.com/",
        "http://api.acme.com.evil.example/",
        "http://cdn.acme.com/",
        "http://127.0.0.1/",
        "http://2130706433/",
        "http://[::1]/",
        "http://localhost/",
        "http://\u{0430}pi.acme.com/",
        "not a url",
    ] {
        let r = n
            .registry
            .invoke(&ctx, "net.url", json!({"url": url}))
            .await;
        assert_eq!(r.status, ToolStatus::Denied, "{url} must be refused");
    }
    assert_eq!(n.runs(0), 0);
    // Case and a trailing dot are the same host.
    let ok = n.ctx(Some(acme()));
    let r = n
        .registry
        .invoke(&ok, "net.url", json!({"url": "https://API.ACME.COM./"}))
        .await;
    assert_eq!(r.status, ToolStatus::Success);
}

#[tokio::test]
async fn a_package_without_a_declaration_gets_no_network() {
    let n = Net::new().await;
    let silent = NetworkScope::new().with_package("silent.pkg", Vec::<String>::new());
    let ctx = n.ctx(Some(silent)).with_attendance(UNATTENDED);
    let r = n
        .registry
        .invoke(&ctx, "net.url", json!({"url": "https://example.com/"}))
        .await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(n.runs(0), 0);
}

#[tokio::test]
async fn grants_never_widen_the_package_list() {
    let n = Net::new().await;
    let ctx = n
        .ctx(Some(acme()))
        .with_grants(Arc::new(AllowAll))
        .with_attendance(UNATTENDED);
    let r = n
        .registry
        .invoke(&ctx, "net.url", json!({"url": "https://evil.example/"}))
        .await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(n.runs(0), 0);
    // A declared host may still be covered by the grant as usual.
    let r = n
        .registry
        .invoke(&ctx, "net.url", json!({"url": "https://api.acme.com/"}))
        .await;
    assert_eq!(r.status, ToolStatus::Success);
}

#[tokio::test]
async fn tools_that_cannot_name_their_hosts_need_a_person_under_a_scope() {
    let n = Net::new().await;
    let ctx = n.ctx(Some(acme())).with_attendance(UNATTENDED);
    for tool in ["net.default", "net.panic"] {
        let r = n
            .registry
            .invoke(&ctx, tool, json!({"url": "https://api.acme.com/"}))
            .await;
        assert_eq!(r.status, ToolStatus::Denied, "{tool}");
        assert_eq!(r.error.as_ref().unwrap().code, "network_not_declared");
    }
    assert_eq!(n.runs(1) + n.runs(3), 0);
    // The installation's own service (the search provider) is not a package host.
    let r = n.registry.invoke(&ctx, "net.service", json!({})).await;
    assert_eq!(r.status, ToolStatus::Success);
    // A closed scope (the run's content could not be read) allows no host.
    let closed = n
        .ctx(Some(NetworkScope::closed("skills unreadable")))
        .with_attendance(UNATTENDED);
    let r = n
        .registry
        .invoke(&closed, "net.url", json!({"url": "https://api.acme.com/"}))
        .await;
    assert_eq!(r.status, ToolStatus::Denied);
}

#[tokio::test]
async fn an_approved_call_adds_only_its_own_host_and_hops_are_still_checked() {
    let n = Net::new().await;
    let ctx = n.ctx(Some(acme()));
    let approve = |args: Value| {
        let ctx = ctx.clone();
        let registry = &n.registry;
        async move {
            let held = registry.invoke(&ctx, "net.url", args).await;
            assert_eq!(held.status, ToolStatus::ApprovalPending);
            let id = held.approval_id.unwrap();
            registry
                .approvals()
                .approve(id, "user:owner", None)
                .await
                .unwrap();
            registry.invoke_approved(&ctx, id).await
        }
    };
    // Same host on the redirect: allowed for this approved call.
    let r =
        approve(json!({"url": "https://evil.example/a", "hop": "https://evil.example/b"})).await;
    assert_eq!(r.status, ToolStatus::Success, "{:?}", r.error);
    // A hop to yet another host is refused even though the call was approved.
    let r = approve(json!({"url": "https://one.example/a", "hop": "https://two.example/"})).await;
    assert_eq!(r.status, ToolStatus::Error);
    assert_eq!(r.error.as_ref().unwrap().code, "network_not_declared");
    assert_eq!(n.runs(0), 1);
    // The approval did not change the run's scope: the host is undeclared again.
    let again = n
        .registry
        .invoke(&ctx, "net.url", json!({"url": "https://evil.example/c"}))
        .await;
    assert_eq!(again.status, ToolStatus::ApprovalPending);
}
