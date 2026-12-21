//! "Use your own account" through AppCore, with the fake vendor CLI and a
//! local server. No real account and no vendor website is involved.

#[path = "../../aai-extagent/tests/support/log_capture.rs"]
mod log_capture;

use aai_app::AppCore;
use aai_app::ext_agents::{
    AccountState, Billing, SignInOptions, SignInResult, SignInVia, VendorPage, VendorSignInView,
};
use aai_core::CoreError;
use aai_core::id::EmployeeId;
use aai_extagent::{PERM_EXTERNAL_AGENT, presets};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, AuditQuery};
use log_capture::LogCapture;
use std::net::TcpListener;
use std::time::Duration;

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");
const ID: &str = "claude-code";
const PRIVATE: [&str; 2] = ["private-person@example.com", "fake-oauth-0123456789"];

struct World {
    core: AppCore,
    owner: Actor,
    server: TcpListener,
    dir: tempfile::TempDir,
}

impl World {
    /// The app with Claude Code's preset pointing at the fake CLI, added but off.
    async fn new(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
            .await
            .unwrap();
        let authority = core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let (session, _) = authority.start_unlocked_session().await.unwrap();
        let owner = session.actor();
        let exe = dir
            .path()
            .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(FAKE, &exe).unwrap();
        let mut spec = presets::claude_code_subscription();
        spec.executable = exe.to_str().unwrap().into();
        spec.custom_cli_acknowledged = true;
        core.ext_agent_save(&owner, spec).await.unwrap();
        core.ext_agent_set_enabled(&owner, ID, false).await.unwrap();
        let w = Self {
            core,
            owner,
            server: TcpListener::bind("127.0.0.1:0").unwrap(),
            dir,
        };
        w.mode(mode);
        w
    }

    fn mode(&self, mode: &str) {
        std::fs::write(self.dir.path().join("mode"), mode).unwrap();
    }

    async fn start(&self) -> VendorSignInView {
        let options = SignInOptions {
            via: SignInVia::Browser,
            time_limit: Duration::from_secs(60),
            status_every: Duration::from_millis(300),
            reach: Some(("127.0.0.1".into(), self.server.local_addr().unwrap().port())),
            reach_limit: Duration::from_secs(5),
        };
        self.core
            .vendor_sign_in_start_with(&self.owner, ID, options)
            .await
            .unwrap()
    }

    async fn view(&self) -> VendorSignInView {
        self.core.vendor_sign_in(ID).await.unwrap()
    }

    async fn ended(&self) -> VendorSignInView {
        for _ in 0..400 {
            let v = self.view().await;
            if v.running.is_none() {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the sign-in did not end");
    }
}

#[tokio::test]
async fn one_click_signs_in_turns_the_app_on_and_keeps_the_account_private() {
    let log = LogCapture::default();
    let _guard = log.start();
    tracing::info!("capture works");
    let w = World::new("ok").await;
    let before = w.view().await;
    assert_eq!(before.account, Some(AccountState::SignedOut));
    assert!(before.installed && !before.in_use);

    assert!(w.start().await.running.is_some());
    let after = w.ended().await;
    assert_eq!(after.last, Some(SignInResult::SignedIn));
    assert!(after.in_use, "the app was turned on");
    assert!(matches!(
        after.account,
        Some(AccountState::SignedIn {
            billing: Billing::Plan,
            ..
        })
    ));

    let out = w.core.vendor_sign_out(&w.owner, ID).await.unwrap();
    assert_eq!(out.account, Some(AccountState::SignedOut));
    assert_eq!(out.last, None);

    let audit = w
        .core
        .security
        .query_audit(&w.owner, &AuditQuery::default())
        .await
        .unwrap()
        .entries;
    let audit = format!("{audit:?}");
    assert!(audit.contains("sign_in") && audit.contains("sign_out"));
    let logged = log.text();
    assert!(logged.contains("capture works"));
    let shown = serde_json::to_string(&after).unwrap();
    for secret in PRIVATE {
        for (place, text) in [("log", &logged), ("audit", &audit), ("screen", &shown)] {
            assert!(!text.contains(secret), "{secret} reached the {place}");
        }
    }
}

#[tokio::test]
async fn one_sign_in_at_a_time_and_cancel_ends_it() {
    let w = World::new("waits").await;
    w.start().await;
    let second = w
        .core
        .vendor_sign_in_start(&w.owner, ID, SignInVia::Browser)
        .await;
    assert!(matches!(second, Err(CoreError::Conflict(_))));
    w.core.vendor_sign_in_cancel(&w.owner, ID).await.unwrap();
    let v = w.ended().await;
    assert_eq!(v.last, Some(SignInResult::Cancelled));
    assert!(!v.in_use);
    // Trying again works, and the emergency stop ends that one.
    w.start().await;
    w.core.ext_agents.stop_all();
    assert_eq!(w.ended().await.last, Some(SignInResult::Stopped));
}

#[tokio::test]
async fn only_a_person_signs_in_or_out_and_only_known_vendors_exist() {
    let w = World::new("ok").await;
    let robot = Actor::Employee(EmployeeId::new());
    assert!(matches!(
        w.core
            .vendor_sign_in_start(&robot, ID, SignInVia::Browser)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        w.core.vendor_sign_out(&robot, ID).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        w.core.vendor_set_default(&robot, None).await,
        Err(CoreError::PermissionDenied(_))
    ));
    // Gemini CLI's sign-in is not allowed for other apps, so it has no card.
    assert!(matches!(
        w.core.vendor_sign_in("gemini-cli").await,
        Err(CoreError::NotFound { .. })
    ));
    assert_eq!(
        w.core.vendor_page(ID, VendorPage::ApiKey).unwrap(),
        "https://platform.claude.com/"
    );
    assert!(
        w.core
            .vendor_page("copilot-cli", VendorPage::ApiKey)
            .is_err()
    );
}

#[tokio::test]
async fn the_default_reaches_only_new_employees_who_may_run_agent_apps() {
    let w = World::new("ok").await;
    let (core, owner) = (&w.core, &w.owner);
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let allow = async |tools: Vec<String>| {
        let mut policy = company.policy.clone();
        policy.allowed_tools.extend(tools);
        let patch = CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        };
        core.org.update_company(company.id, patch).await.unwrap();
    };
    let hire = async |name: &str, tools: Vec<String>| {
        let mut new = NewEmployee::new(company.id, name, "Developer", RoleKind::Specialist);
        new.profile.tool_permissions = tools;
        // The owner hires them: the default may reach only such hires (S136).
        core.admin_hire_employee(owner, new).await.unwrap().id
    };
    let on = async |e: EmployeeId| core.ext_agent_staffing(e).await.unwrap();
    let may = || vec![PERM_EXTERNAL_AGENT.to_string()];
    assert!(!w.view().await.employees_allowed);
    allow(may()).await;
    assert!(w.view().await.employees_allowed);

    let before = hire("Early", may()).await;
    // Not in use yet, so it cannot be the default.
    assert!(matches!(
        core.vendor_set_default(owner, Some(ID)).await,
        Err(CoreError::Invalid(_))
    ));
    core.ext_agent_set_enabled(owner, ID, true).await.unwrap();
    core.vendor_set_default(owner, Some(ID)).await.unwrap();
    assert!(w.view().await.default_for_new);

    let after = hire("Late", may()).await;
    let without = hire("Writer", vec![]).await;
    assert_eq!(on(before).await, None);
    assert_eq!(on(without).await, None);
    assert_eq!(on(after).await.as_deref(), Some(ID));
    // Nobody works through it once the company's policy forbids it.
    allow(vec![]).await;
    assert_eq!(on(after).await, None);
    allow(may()).await;
    // Set by hand wins, and the default can be taken back.
    core.ext_agent_set_staffing(owner, after, None)
        .await
        .unwrap();
    assert_eq!(on(after).await, None);
    core.vendor_set_default(owner, None).await.unwrap();
    assert!(!w.view().await.default_for_new);
}

/// S144: the hire is done before the owner's own decision is marked, so a
/// mark that cannot be written leaves the hire standing and reported as
/// done. The default then does not reach that employee (it fails closed).
#[tokio::test]
async fn a_hire_whose_owner_mark_fails_is_still_a_hire_without_the_default() {
    let w = World::new("ok").await;
    let (core, owner) = (&w.core, &w.owner);
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap();
    let mut policy = company.policy.clone();
    policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
    let patch = CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    };
    core.org.update_company(company.id, patch).await.unwrap();
    core.ext_agent_set_enabled(owner, ID, true).await.unwrap();
    core.vendor_set_default(owner, Some(ID)).await.unwrap();
    aai_storage::sqlx::query(
        "CREATE TRIGGER mark_fails BEFORE INSERT ON settings
           WHEN NEW.key LIKE 'ext_agent.owner_confirmed.%' BEGIN
           SELECT RAISE(ABORT, 'database or disk is full');
         END",
    )
    .execute(core.db.pool())
    .await
    .unwrap();
    let mut new = NewEmployee::new(company.id, "Late", "Developer", RoleKind::Specialist);
    new.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.to_string()];
    let hired = core
        .admin_hire_employee(owner, new)
        .await
        .expect("the hire is reported as done");
    assert_eq!(core.org.get_employee(hired.id).await.unwrap().name, "Late");
    assert_eq!(core.ext_agent_staffing(hired.id).await.unwrap(), None);
}
