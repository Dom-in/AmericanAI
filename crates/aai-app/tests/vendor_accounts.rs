//! Several accounts of one vendor app through AppCore, with the fake Claude
//! Code. No real account, vendor website or credential file is involved.

#[path = "../../aai-extagent/tests/support/log_capture.rs"]
mod log_capture;

use aai_app::AppCore;
use aai_app::cli_chat::{CliChatAnswer, CliChatEnd, CliChatRequest};
use aai_app::ext_agents::{AccountState, SignInOptions, SignInResult, SignInVia, VendorSignInView};
use aai_app::thinking::ThinkingScope;
use aai_budget::Origin;
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_extagent::{CancellationToken, PERM_EXTERNAL_AGENT, presets};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_projectkit::helper::{HelperHost, HelperService, HostRun};
use aai_security::{
    Actor, AuditQuery, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority, UserId,
};
use log_capture::LogCapture;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");
const FIRST: &str = "claude-code";
const PASSWORD: &str = "a-long-Passw0rd";
const PRIVATE: [&str; 2] = ["private-person@example.com", "fake-oauth-0123456789"];

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    server: TcpListener,
    dir: tempfile::TempDir,
}

async fn log_in(authority: &SessionAuthority, user: UserId) -> Actor {
    let secret = Secret::new(PASSWORD.to_string());
    authority.login(user, &secret).await.unwrap().0.actor()
}

/// The app with its first Claude account signed in and in use.
async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(PASSWORD)))
        .await
        .unwrap();
    let owner = log_in(&authority, boot.owner.id).await;
    let exe = dir
        .path()
        .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(FAKE, &exe).unwrap();
    std::fs::write(dir.path().join("signed-in"), "the first login").unwrap();
    let mut spec = presets::claude_code_subscription();
    spec.executable = exe.to_str().unwrap().into();
    core.ext_agent_save(&owner, spec).await.unwrap();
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
    World {
        core,
        authority,
        owner,
        company: company.id,
        server: TcpListener::bind("127.0.0.1:0").unwrap(),
        dir,
    }
}

impl World {
    async fn person(&self, role: Role, scope: CompanyScope) -> Actor {
        let new = NewUser {
            display_name: format!("{role:?}"),
            role,
            scope,
            credential: NewCredential::password(PASSWORD),
        };
        let user = self
            .core
            .security
            .create_user(&self.owner, new)
            .await
            .unwrap();
        log_in(&self.authority, user.id).await
    }

    fn mode(&self, mode: &str) {
        std::fs::write(self.dir.path().join("mode"), mode).unwrap();
    }

    /// The first account's login is what it was before the test.
    fn first_is_untouched(&self) -> bool {
        std::fs::read_to_string(self.dir.path().join("signed-in"))
            .is_ok_and(|s| s == "the first login")
    }

    fn folder(&self, id: &str) -> PathBuf {
        self.dir.path().join("ws").join(".agent-accounts").join(id)
    }

    async fn add(&self, name: &str) -> VendorSignInView {
        self.core
            .vendor_account_add(&self.owner, FIRST, name)
            .await
            .unwrap()
    }

    async fn start(&self, id: &str) -> Result<VendorSignInView, CoreError> {
        let options = SignInOptions {
            via: SignInVia::Browser,
            time_limit: Duration::from_secs(60),
            status_every: Duration::from_millis(300),
            reach: Some(("127.0.0.1".into(), self.server.local_addr().unwrap().port())),
            reach_limit: Duration::from_secs(5),
        };
        self.core
            .vendor_sign_in_start_with(&self.owner, id, options)
            .await
    }

    async fn ended(&self, id: &str) -> VendorSignInView {
        for _ in 0..400 {
            let v = self.core.vendor_sign_in(id).await.unwrap();
            if v.running.is_none() {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the sign-in did not end");
    }

    /// A further account, signed in.
    async fn signed_in(&self, name: &str) -> VendorSignInView {
        let id = self.add(name).await.agent_id;
        self.start(&id).await.unwrap();
        self.ended(&id).await
    }

    async fn hire(&self, name: &str, agent: &str) -> EmployeeId {
        let mut new = NewEmployee::new(self.company, name, "Writer", RoleKind::Specialist);
        new.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into()];
        let id = self.core.org.hire_employee(new).await.unwrap().id;
        self.core
            .ext_agent_set_staffing(&self.owner, id, Some(agent))
            .await
            .unwrap();
        self.core.cli_chat_allow(&self.owner, id).await.unwrap();
        id
    }

    async fn ask(&self, employee: EmployeeId, message: &str) -> CliChatAnswer {
        let req = CliChatRequest {
            employee,
            conversation: vec![],
            message: message.into(),
            instructions: None,
            model: None,
            origin: Origin::Owner,
            cancel: CancellationToken::new(),
            reply: None,
        };
        self.core
            .cli_chat_answer(req, Arc::new(|_| {}))
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_second_account_signs_in_beside_the_first_and_each_has_its_own_state() {
    let log = LogCapture::default();
    let _guard = log.start();
    tracing::info!("capture works");
    let w = world().await;
    let added = w.add("Work").await;
    let id = added.agent_id.clone();
    assert_eq!(added.name.as_deref(), Some("Work"));
    assert_eq!(added.account_of.as_deref(), Some(FIRST));
    assert_eq!(added.account, Some(AccountState::SignedOut));
    assert!(!added.in_use && !id.to_lowercase().contains("work"));
    assert!(w.folder(&id).is_dir());

    w.start(&id).await.unwrap();
    let after = w.ended(&id).await;
    assert_eq!(after.last, Some(SignInResult::SignedIn));
    assert!(after.in_use);
    assert!(w.folder(&id).join("signed-in").exists());

    let all = w.core.vendor_accounts(FIRST).await.unwrap();
    assert_eq!(all.len(), 2);
    assert!(all[0].in_use && all[0].name.is_none());

    // Signing one out leaves the other alone, both ways round.
    let out = w.core.vendor_sign_out(&w.owner, &id).await.unwrap();
    assert_eq!(out.account, Some(AccountState::SignedOut));
    assert!(w.first_is_untouched());
    w.start(&id).await.unwrap();
    w.ended(&id).await;
    w.core.vendor_sign_out(&w.owner, FIRST).await.unwrap();
    assert!(w.folder(&id).join("signed-in").exists());

    let audit = w
        .core
        .security
        .query_audit(&w.owner, &AuditQuery::default())
        .await
        .unwrap();
    let audit = format!("{:?}", audit.entries);
    assert!(audit.contains("account_add"));
    let shown = serde_json::to_string(&all).unwrap();
    let logged = log.text();
    assert!(logged.contains("capture works"));
    for secret in PRIVATE {
        for text in [&logged, &audit, &shown] {
            assert!(!text.contains(secret), "{secret}");
        }
    }
}

#[tokio::test]
async fn an_employee_works_through_exactly_the_account_the_owner_chose() {
    let w = world().await;
    let id = w.signed_in("Work").await.agent_id;
    let ada = w.hire("Ada", FIRST).await;
    let bo = w.hire("Bo", &id).await;
    let folder = format!("env:CLAUDE_CONFIG_DIR={}", w.folder(&id).display());

    let hers = w.ask(ada, "scenario:facts").await;
    assert_eq!(hers.agent_id, FIRST);
    assert!(!hers.text.contains("CLAUDE_CONFIG_DIR"), "{}", hers.text);
    let theirs = w.ask(bo, "scenario:facts").await;
    assert_eq!(theirs.agent_id, id);
    assert!(theirs.text.contains(&folder), "{}", theirs.text);
    let view = w.core.vendor_sign_in(&id).await.unwrap();
    assert_eq!(view.used_by, ["Bo"]);
}

/// The owner's rule: plan limits are not got around. An employee whose
/// account is used up waits, and nothing moves them to another account.
#[tokio::test]
async fn a_used_up_account_is_never_replaced_by_another_of_the_same_vendor() {
    let w = world().await;
    let id = w.signed_in("Work").await.agent_id;
    // Both ways round: from the further account and from the first one.
    for (name, own) in [("Bo", id.as_str()), ("Ada", FIRST)] {
        let who = w.hire(name, own).await;
        for (message, started) in [("scenario:limit", true), ("hi", false), ("hi", false)] {
            let a = w.ask(who, message).await;
            assert!(matches!(a.end, CliChatEnd::PlanLimit { .. }), "{a:?}");
            assert_eq!((a.agent_id.as_str(), a.latency_ms > 0), (own, started));
        }
        let still = w.core.ext_agent_staffing(who).await.unwrap();
        assert_eq!(still.as_deref(), Some(own));
        if name == "Bo" {
            // The limit is that account's alone: the other is not held up.
            let other = w.hire("Cy", FIRST).await;
            assert_eq!(w.ask(other, "hi").await.end, CliChatEnd::Done);
        }
    }
    // A signed-out account is not replaced either.
    w.core.vendor_sign_out(&w.owner, &id).await.unwrap();
    let dee = w.hire("Dee", &id).await;
    assert!(matches!(
        w.ask(dee, "hi").await.end,
        CliChatEnd::PlanLimit { .. }
    ));
    // No account of an agent app is something a fallback order can name.
    let pool = w.core.connected_pool().await.unwrap();
    assert!(pool.entries.is_empty(), "{:?}", pool.entries);
}

/// All accounts of one app count against the same cap, so a second account
/// does not let more work run at once.
#[tokio::test]
async fn accounts_of_one_vendor_do_not_work_at_the_same_time() {
    let w = Arc::new(world().await);
    let id = w.signed_in("Work").await.agent_id;
    let ada = w.hire("Ada", FIRST).await;
    let bo = w.hire("Bo", &id).await;
    let beat = w.dir.path().join("beat");
    let message = format!(
        "scenario:hang {}",
        beat.to_string_lossy().replace('\\', "/")
    );
    let running = tokio::spawn({
        let w = w.clone();
        async move { w.ask(ada, &message).await }
    });
    for _ in 0..600 {
        if beat.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(beat.exists(), "it was started");
    let CliChatEnd::Busy { reason } = w.ask(bo, "hi").await.end else {
        panic!("it was not held back");
    };
    assert!(reason.starts_with("Claude Code is busy"), "{reason}");
    w.core.set_emergency_stop(true).await.unwrap();
    assert_eq!(running.await.unwrap().end, CliChatEnd::Stopped);
}

#[tokio::test]
async fn removing_signs_out_first_and_takes_only_its_own_folder() {
    let w = world().await;
    let id = w.signed_in("Work").await.agent_id;
    let other = w.signed_in("Private").await.agent_id;
    let bo = w.hire("Bo", &id).await;
    let remove = async |id: &str| w.core.vendor_account_remove(&w.owner, id).await;

    // Employees are never moved without being asked about.
    match remove(&id).await {
        Err(CoreError::Conflict(why)) => assert!(why.contains("Bo"), "{why}"),
        r => panic!("{r:?}"),
    }
    w.core
        .ext_agent_set_staffing(&w.owner, bo, None)
        .await
        .unwrap();
    w.core
        .vendor_set_default(&w.owner, Some(&id))
        .await
        .unwrap();

    // The vendor's app could not sign out: all of it stays, still usable.
    w.mode("stuck");
    assert!(remove(&id).await.is_err());
    let kept = w.core.vendor_sign_in(&id).await.unwrap();
    assert!(kept.in_use && kept.default_for_new);
    assert!(w.folder(&id).join("signed-in").exists());

    w.mode("ok");
    remove(&id).await.unwrap();
    assert!(!w.folder(&id).exists());
    assert!(matches!(
        w.core.vendor_sign_in(&id).await,
        Err(CoreError::NotFound { .. })
    ));
    assert!(w.folder(&other).join("signed-in").exists());
    assert!(w.first_is_untouched());
    let left = w.core.vendor_accounts(FIRST).await.unwrap();
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|v| !v.default_for_new));

    // The first account is the computer's own: it is never removed here.
    assert!(matches!(remove(FIRST).await, Err(CoreError::Invalid(_))));
    // Without the app there is nothing to sign out with.
    std::fs::remove_file(
        w.dir
            .path()
            .join(format!("claude{}", std::env::consts::EXE_SUFFIX)),
    )
    .unwrap();
    assert!(matches!(remove(&other).await, Err(CoreError::Invalid(_))));
    assert!(w.folder(&other).join("signed-in").exists());
}

/// An old Git; its update runs until it is stopped.
struct OldGit;

#[async_trait::async_trait]
impl HelperHost for OldGit {
    fn find(&self, program: &str) -> Option<PathBuf> {
        match program {
            "winget" => Some("winget".into()),
            "git" => Some("C:/Program Files/Git/cmd/git.exe".into()),
            _ => None,
        }
    }

    async fn run(
        &self,
        _program: &Path,
        args: Vec<String>,
        _timeout: Duration,
        cancel: &CancellationToken,
    ) -> HostRun {
        let text = match args[0].as_str() {
            "--version" => "git version 2.55.0.windows.1",
            "show" => "Version\n-------\n2.56.1.2\n",
            "upgrade" => {
                cancel.cancelled().await;
                return HostRun::Cancelled;
            }
            _ => "",
        };
        HostRun::Exited {
            code: Some(0),
            text: text.into(),
        }
    }

    async fn refresh_path(&self) {}

    // GitHub's test computers run everything as administrator, and nothing is
    // offered there.
    fn elevated(&self) -> bool {
        false
    }

    fn installer_running(&self, _package: &str) -> bool {
        false
    }

    fn unseen_installer_wait(&self) -> Duration {
        Duration::ZERO
    }
}

#[tokio::test]
async fn no_account_is_used_while_a_program_is_updated() {
    let mut w = world().await;
    w.core.helper_apps = HelperService::new(Arc::new(OldGit));
    let work = w.signed_in("Work").await.agent_id;
    let private = w.signed_in("Private").await.agent_id;
    let unused = w.add("Unused").await.agent_id;
    let staff = [w.hire("Ada", &work).await, w.hire("Ben", &private).await];
    w.core.helper_apps.check_updates().await;
    let offer = w.core.helper_apps.view("git").await.unwrap().offer.unwrap();
    let update = || {
        w.core
            .helper_app_start(&w.owner, "git", offer.action, &offer.consent)
    };

    // A sign-in to a further account keeps an update out.
    w.mode("waits");
    w.start(&unused).await.unwrap();
    let refused = update().await.unwrap_err().to_string();
    assert!(refused.contains("a sign-in is running"), "{refused}");
    w.core
        .vendor_sign_in_cancel(&w.owner, &unused)
        .await
        .unwrap();
    w.ended(&unused).await;
    w.mode("ok");

    // And an update keeps every account out.
    let job = update().await.unwrap();
    for employee in staff {
        let end = w.ask(employee, "Hello").await.end;
        assert!(
            matches!(&end, CliChatEnd::Busy { reason } if reason.contains("is being updated")),
            "{end:?}"
        );
    }
    assert!(matches!(
        w.start(&unused).await,
        Err(CoreError::Conflict(_))
    ));
    let removed = w.core.vendor_account_remove(&w.owner, &unused).await;
    assert!(
        matches!(removed, Err(CoreError::Conflict(_))),
        "{removed:?}"
    );
    assert!(w.folder(&unused).exists());
    let window = w.core.ext_agent_open_login(&w.owner, FIRST).await;
    assert!(matches!(window, Err(CoreError::Conflict(_))), "{window:?}");
    let out = w.core.vendor_sign_out(&w.owner, &work).await;
    assert!(matches!(out, Err(CoreError::Conflict(_))), "{out:?}");

    // Afterwards everything goes on, still signed in.
    w.core
        .helper_app_cancel(&w.owner, &job.id.to_string())
        .await
        .unwrap();
    for _ in 0..100 {
        if w.core.helper_apps.updating().is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for employee in staff {
        let end = w.ask(employee, "Hello").await.end;
        assert_eq!(end, CliChatEnd::Done);
    }
    w.start(&unused).await.unwrap();
    assert!(w.ended(&unused).await.in_use);
}

#[tokio::test]
async fn people_of_one_company_get_no_name_of_another() {
    let w = world().await;
    let id = w.signed_in("Divorce lawyer").await.agent_id;
    w.hire("Zofia", &id).await;
    let farm = w
        .core
        .org
        .create_company(NewCompany::named("Farm"))
        .await
        .unwrap();
    let shown = |v: &dyn std::fmt::Debug| format!("{v:?}");
    let quiet = |text: String| {
        assert!(!text.contains("Zofia"), "{text}");
        assert!(!text.contains("lawyer"), "{text}");
    };
    for role in [Role::Manager, Role::Member, Role::Viewer] {
        let p = w.person(role, CompanyScope::only([farm.id])).await;
        let seen = w.core.vendor_accounts_for(&p, FIRST).await.unwrap();
        assert_eq!(seen.len(), 1, "{role:?}: only the app's first account");
        quiet(shown(&seen));
        quiet(shown(&w.core.vendor_sign_in_for(&p, FIRST).await.unwrap()));
        for refused in [
            w.core.vendor_sign_in_for(&p, &id).await,
            w.core.vendor_sign_in_cancel(&p, &id).await,
            w.core.vendor_sign_out(&p, &id).await,
        ] {
            assert!(
                matches!(refused, Err(CoreError::PermissionDenied(_))),
                "{role:?}: {refused:?}"
            );
            quiet(shown(&refused));
        }
    }
    quiet(shown(&w.core.vendor_sign_ins().await.unwrap()));

    let admin = w.person(Role::Admin, CompanyScope::All).await;
    for actor in [&w.owner, &admin] {
        let seen = w.core.vendor_accounts_for(actor, FIRST).await.unwrap();
        assert_eq!(seen[1].name.as_deref(), Some("Divorce lawyer"));
        assert_eq!(seen[1].used_by, ["Zofia"]);
    }
    assert!(w.core.vendor_sign_in(&id).await.unwrap().in_use);
}

/// People of the company read what its employees run into.
#[tokio::test]
async fn work_calls_a_further_account_by_its_app_only() {
    let w = world().await;
    let id = w.signed_in("Divorce lawyer").await.agent_id;
    let mut new = NewEmployee::new(w.company, "Zofia", "Writer", RoleKind::Specialist);
    new.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into()];
    let zofia = w.core.org.hire_employee(new).await.unwrap().id;
    w.core
        .ext_agent_set_staffing(&w.owner, zofia, Some(&id))
        .await
        .unwrap();
    let quiet = |text: String| {
        assert!(text.contains("Claude Code"), "{text}");
        assert!(!text.contains("lawyer"), "{text}");
    };
    let scope = ThinkingScope::Employee(zofia);
    let thinking = w.core.thinking_view(&w.owner, scope).await.unwrap();
    quiet(format!("{thinking:?}"));
    // The first use is asked for, then the account is off.
    let asked = w.ask(zofia, "hi").await.end;
    assert!(
        matches!(asked, CliChatEnd::NeedsApproval { .. }),
        "{asked:?}"
    );
    quiet(format!("{asked:?}"));
    let cards = w.core.ext_agent_approvals().await.unwrap();
    assert_eq!(cards.len(), 1);
    quiet(format!("{cards:?}"));
    w.core
        .ext_agent_set_enabled(&w.owner, &id, false)
        .await
        .unwrap();
    let off = w.ask(zofia, "hi").await.end;
    assert!(matches!(off, CliChatEnd::NotAllowed { .. }), "{off:?}");
    quiet(format!("{off:?}"));
}

#[tokio::test]
async fn the_older_login_window_does_not_open_for_a_further_account() {
    let w = world().await;
    let id = w.add("Work").await.agent_id;
    let refused = w.core.ext_agent_open_login(&w.owner, &id).await;
    assert!(matches!(refused, Err(CoreError::Invalid(_))), "{refused:?}");
    assert!(!w.folder(&id).join("signed-in").exists());
}

#[tokio::test]
async fn one_sign_in_at_a_time_for_all_accounts_of_an_app() {
    let w = world().await;
    let (a, b) = (
        w.add("Work").await.agent_id,
        w.add("Private").await.agent_id,
    );
    w.mode("waits");
    w.start(&a).await.unwrap();
    assert!(matches!(w.start(&b).await, Err(CoreError::Conflict(_))));
    assert!(matches!(
        w.core.vendor_account_remove(&w.owner, &a).await,
        Err(CoreError::Conflict(_))
    ));
    w.core.vendor_sign_in_cancel(&w.owner, &a).await.unwrap();
    assert_eq!(w.ended(&a).await.last, Some(SignInResult::Cancelled));
    w.mode("ok");
    w.start(&b).await.unwrap();
    assert!(w.ended(&b).await.in_use);
}

#[tokio::test]
async fn only_the_owner_adds_accounts_and_only_through_the_right_door() {
    let w = world().await;
    let robot = Actor::Employee(EmployeeId::new());
    let id = w.add("Work").await.agent_id;
    assert!(matches!(
        w.core.vendor_account_add(&robot, FIRST, "Mine").await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(matches!(
        w.core.vendor_account_remove(&robot, &id).await,
        Err(CoreError::PermissionDenied(_))
    ));
    for (of, name) in [
        (FIRST, " "),
        ("copilot-cli", "Work"),
        ("antigravity", "Work"),
        (id.as_str(), "Work"),
    ] {
        let r = w.core.vendor_account_add(&w.owner, of, name).await;
        assert!(matches!(r, Err(CoreError::Invalid(_))), "{of}: {r:?}");
    }
    let twice = w.core.vendor_account_add(&w.owner, FIRST, "WORK ").await;
    assert!(matches!(twice, Err(CoreError::Conflict(_))));

    // The general agent list can neither make one nor drop one with its login.
    let mut made = presets::claude_code_subscription();
    made.id = format!("claude-code-account-{}", "0".repeat(32));
    made.account_of = Some(FIRST.into());
    made.account_dir = Some(w.dir.path().join(&made.id));
    assert!(matches!(
        w.core.ext_agent_save(&w.owner, made).await,
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        w.core.ext_agent_remove(&w.owner, &id).await,
        Err(CoreError::Invalid(_))
    ));
    assert!(w.folder(&id).is_dir());
}

/// The folders hold the vendor's own login: no backup contains them.
#[test]
fn backups_leave_the_account_folders_out() {
    use aai_app::backups::{AGENT_ACCOUNTS_DIR_NAME, data_layout};
    let data = std::path::Path::new("data");
    let accounts = data.join(AGENT_ACCOUNTS_DIR_NAME);
    for root in &data_layout(data).roots {
        assert!(!accounts.starts_with(&root.path), "{root:?}");
        assert!(!root.path.starts_with(&accounts), "{root:?}");
    }
}
