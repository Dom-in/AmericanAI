//! Who may add, change, switch and remove an external agent, and who may
//! approve the first use of a program that is not a known vendor CLI (S61).
//! An agent that works on the vendor's sign-in runs on the owner's own
//! account and plan: only the owner may connect, switch on or approve it
//! (S123).

use aai_app::AppCore;
use aai_app::ext_agents::ExtRunInput;
use aai_app::ext_agents::{OWNERS_KEY_WARNING, OWNERS_OWN_ACCOUNT};
use aai_core::CoreError;
use aai_core::id::CompanyId;
use aai_extagent::{
    Allowance, ApiKeyConfig, AuthConfig, AuthMode, ExternalAgentSpec, OutputFormat,
    PERM_CHANGE_FILES, PERM_EXTERNAL_AGENT, PromptDelivery, RunOutcome, RunStyle, Worktree,
};
use aai_org::{CompanyPatch, NewCompany, NewEmployee, RoleKind};
use aai_security::{Actor, CompanyScope, NewCredential, NewUser, Role, Secret, SessionAuthority};
use std::path::Path;
use std::process::Command;

const FAKE: &str = env!("CARGO_BIN_EXE_aai-app-fake-cli");

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

fn spec(id: &str) -> ExternalAgentSpec {
    ExternalAgentSpec {
        id: id.into(),
        display_name: format!("Fake {id}"),
        executable: FAKE.into(),
        args: vec!["writes".into(), "{prompt_file}".into()],
        prompt_delivery: PromptDelivery::FileArgument,
        output_format: OutputFormat::ClaudeStreamJson,
        env_passthrough: vec![],
        timeout_secs: 60,
        max_output_bytes: 1024 * 1024,
        version_args: vec!["--version".into()],
        default_model: None,
        auth: AuthConfig {
            mode: AuthMode::VendorLogin,
            vendor_login: Allowance::Allowed,
            api_key: Allowance::Allowed,
            terms_source: "test".into(),
            login: None,
            status: None,
            key: None,
        },
        run_style: RunStyle::Headless,
        max_concurrent_runs: 1,
        concurrency_warning_acknowledged: false,
        concurrency_group: None,
        custom_cli_acknowledged: true,
        api_key_exposure_acknowledged: false,
        sandbox_notes: String::new(),
        account_of: None,
        account_dir: None,
    }
}

/// Claude Code on an API key of the company's own, run with `--bare` so it
/// never reads a stored claude.ai sign-in: not the owner's.
fn key_spec(id: &str) -> ExternalAgentSpec {
    let mut s = aai_extagent::presets::claude_code_api_key();
    s.id = id.into();
    s.executable = format!("C:/tools/claude{}", std::env::consts::EXE_SUFFIX);
    s.auth.key = Some(ApiKeyConfig {
        env_var: "ANTHROPIC_API_KEY".into(),
        secret_ref: format!("ext-agent/{id}"),
    });
    s.api_key_exposure_acknowledged = true;
    s
}

/// Refused because only the owner accepts what an API key exposes to the
/// app: the plain reason the app translates.
fn not_the_owners_key<T: std::fmt::Debug>(r: Result<T, CoreError>, who: &str) {
    match r {
        Err(CoreError::PermissionDenied(why)) => assert_eq!(why, OWNERS_KEY_WARNING, "{who}"),
        other => panic!("{who} was not refused as the owner's key decision: {other:?}"),
    }
}

/// Refused as the owner's own: the plain reason the app translates.
fn not_the_owner<T: std::fmt::Debug>(r: Result<T, CoreError>, who: &str) {
    match r {
        Err(CoreError::PermissionDenied(why)) => assert_eq!(why, OWNERS_OWN_ACCOUNT, "{who}"),
        other => panic!("{who} was not refused as the owner's own: {other:?}"),
    }
}

struct World {
    core: AppCore,
    authority: SessionAuthority,
    owner: Actor,
    company: CompanyId,
    dir: tempfile::TempDir,
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(&dir.path().join("ws"))
        .await
        .unwrap();
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap()
        .0
        .actor();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    World {
        core,
        authority,
        owner,
        company,
        dir,
    }
}

impl World {
    /// A signed-in person: admins see every company, the others only this one.
    async fn person(&self, name: &str, role: Role) -> Actor {
        let scope = if role == Role::Admin {
            CompanyScope::All
        } else {
            CompanyScope::only([self.company])
        };
        let new = NewUser {
            display_name: name.into(),
            role,
            scope,
            credential: NewCredential::password(password(name)),
        };
        let user = self
            .core
            .security
            .create_user(&self.owner, new)
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    /// A first-use approval request for the saved agent `id`.
    async fn first_use_request(&self, id: &str) -> String {
        let mut policy = self
            .core
            .org
            .get_company(self.company)
            .await
            .unwrap()
            .policy;
        policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
        let patch = CompanyPatch {
            policy: Some(policy),
            ..Default::default()
        };
        self.core
            .org
            .update_company(self.company, patch)
            .await
            .unwrap();
        let mut hire = NewEmployee::new(self.company, "Ada", "Developer", RoleKind::Specialist);
        hire.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into(), PERM_CHANGE_FILES.into()];
        let ada = self.core.org.hire_employee(hire).await.unwrap().id;
        self.core
            .ext_agent_set_repo_trusted(&self.owner, self.company, "repo-1", true)
            .await
            .unwrap();
        let root = self.dir.path().join("worktrees");
        let wt = root.join("w1");
        std::fs::create_dir_all(&wt).unwrap();
        git(&wt, &["init", "-q"]);
        std::fs::write(wt.join("README.md"), "hello\n").unwrap();
        git(&wt, &["add", "README.md"]);
        git(&wt, &["commit", "-q", "-m", "init"]);
        git(&wt, &["branch", "base"]);
        let input = ExtRunInput {
            company: self.company,
            employee: ada,
            launch_ref: "t1".into(),
            repository: "repo-1".into(),
            own_folder: None,
            spec_id: id.into(),
            worktree: Worktree::open(&wt, &root).unwrap(),
            prompt: "add hello".into(),
            base_ref: Some("base".into()),
            permissions: None,
        };
        match self.core.ext_agent_run(input).await.unwrap() {
            RunOutcome::NeedsApproval { request } => request.id,
            other => panic!("the first use needs a person, got {other:?}"),
        }
    }
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(ok.success(), "git {args:?}");
}

fn refused<T: std::fmt::Debug>(r: Result<T, CoreError>, who: &str) {
    assert!(r.is_err(), "{who} was allowed: {r:?}");
}

#[tokio::test]
async fn only_the_owner_or_an_admin_adds_switches_or_removes_an_agent() {
    let w = world().await;
    let admin = w.person("Ann", Role::Admin).await;
    w.core.ext_agent_save(&w.owner, spec("kept")).await.unwrap();
    for (name, role) in [
        ("Max", Role::Manager),
        ("Mia", Role::Member),
        ("Vic", Role::Viewer),
    ] {
        let p = w.person(name, role).await;
        refused(w.core.ext_agent_save(&p, spec("new")).await, name);
        let mut renamed = spec("kept");
        renamed.display_name = "Renamed".into();
        refused(w.core.ext_agent_save(&p, renamed).await, name);
        refused(w.core.ext_agent_set_enabled(&p, "kept", false).await, name);
        refused(w.core.ext_agent_remove(&p, "kept").await, name);
    }
    let kept = w.core.ext_agent_status("kept").await.unwrap();
    assert!(kept.saved && kept.enabled);
    assert_eq!(
        kept.spec,
        spec("kept"),
        "nobody without the right changed it"
    );
    assert!(matches!(
        w.core.ext_agent_status("new").await,
        Err(CoreError::NotFound { .. })
    ));

    // Only the owner accepts what the key exposes; the admin manages it after.
    not_the_owners_key(
        w.core.ext_agent_save(&admin, key_spec("added")).await,
        "admin",
    );
    w.core
        .ext_agent_save(&w.owner, key_spec("added"))
        .await
        .unwrap();
    w.core
        .ext_agent_set_enabled(&admin, "added", false)
        .await
        .unwrap();
    assert!(w.core.ext_agent_remove(&admin, "added").await.unwrap());
    w.core
        .ext_agent_set_enabled(&w.owner, "kept", false)
        .await
        .unwrap();
    assert!(w.core.ext_agent_remove(&w.owner, "kept").await.unwrap());
}

#[tokio::test]
async fn what_a_saved_agent_runs_cannot_be_changed_in_place() {
    let w = world().await;
    w.core.ext_agent_save(&w.owner, spec("fake")).await.unwrap();

    // A new name and another sign-in mode are fine.
    let mut renamed = spec("fake");
    renamed.display_name = "Our agent".into();
    w.core.ext_agent_save(&w.owner, renamed).await.unwrap();

    // Another program or other arguments under the same id are refused,
    // even for the owner: remove it and add it under a new id instead.
    let mut other_args = spec("fake");
    other_args.display_name = "Our agent".into();
    other_args.args.push("--more".into());
    let mut other_program = spec("fake");
    other_program.executable = "C:/Windows/System32/cmd.exe".into();
    for s in [other_args, other_program] {
        assert!(matches!(
            w.core.ext_agent_save(&w.owner, s).await,
            Err(CoreError::Conflict(_))
        ));
    }
    let now = w.core.ext_agent_status("fake").await.unwrap().spec;
    assert_eq!(now.display_name, "Our agent");
    assert_eq!(now.args, spec("fake").args);
    assert_eq!(now.executable, FAKE);
}

#[tokio::test]
async fn the_first_use_of_an_unknown_program_on_the_owners_sign_in_needs_the_owner() {
    let w = world().await;
    let admin = w.person("Ann", Role::Admin).await;
    let manager = w.person("Max", Role::Manager).await;
    let member = w.person("Mia", Role::Member).await;
    let viewer = w.person("Vic", Role::Viewer).await;
    w.core.ext_agent_save(&w.owner, spec("fake")).await.unwrap();
    let request = w.first_use_request("fake").await;
    for (who, p) in [
        ("manager", &manager),
        ("member", &member),
        ("viewer", &viewer),
    ] {
        refused(w.core.ext_agent_decide(p, &request, true).await, who);
    }
    // S123: even an admin, as the program works on the owner's own account.
    not_the_owner(
        w.core.ext_agent_decide(&admin, &request, true).await,
        "admin",
    );
    assert_eq!(w.core.ext_agent_approvals().await.unwrap().len(), 1);
    w.core
        .ext_agent_decide(&w.owner, &request, true)
        .await
        .unwrap();
    assert!(w.core.ext_agent_approvals().await.unwrap().is_empty());
}

#[tokio::test]
async fn only_the_owner_connects_or_switches_on_an_agent_on_their_own_sign_in() {
    let w = world().await;
    let people = [
        ("admin", w.person("Ann", Role::Admin).await),
        ("manager", w.person("Max", Role::Manager).await),
        ("member", w.person("Mia", Role::Member).await),
    ];
    w.core.ext_agent_save(&w.owner, spec("kept")).await.unwrap();
    w.core
        .ext_agent_set_enabled(&w.owner, "kept", false)
        .await
        .unwrap();
    let hire = NewEmployee::new(w.company, "Ada", "Developer", RoleKind::Specialist);
    let ada = w.core.org.hire_employee(hire).await.unwrap().id;
    for (who, p) in &people {
        not_the_owner(w.core.ext_agent_save(p, spec("new")).await, who);
        not_the_owner(w.core.ext_agent_set_enabled(p, "kept", true).await, who);
        not_the_owner(w.core.ext_agent_open_login(p, "kept").await, who);
        not_the_owner(
            w.core.ext_agent_set_staffing(p, ada, Some("kept")).await,
            who,
        );
        not_the_owner(w.core.vendor_set_default(p, Some("kept")).await, who);
    }
    assert!(!w.core.ext_agent_status("kept").await.unwrap().enabled);
    assert_eq!(w.core.ext_agent_staffing(ada).await.unwrap(), None);

    // The owner may; anyone with the right may still switch it off.
    w.core
        .ext_agent_set_enabled(&w.owner, "kept", true)
        .await
        .unwrap();
    w.core
        .ext_agent_set_staffing(&w.owner, ada, Some("kept"))
        .await
        .unwrap();
    assert_eq!(
        w.core.ext_agent_staffing(ada).await.unwrap().as_deref(),
        Some("kept")
    );
    w.core
        .ext_agent_set_enabled(&people[0].1, "kept", false)
        .await
        .unwrap();
    // An agent on the company's own API key is the admin's to manage, but
    // only the owner accepts what the key exposes to it.
    not_the_owners_key(
        w.core.ext_agent_save(&people[0].1, key_spec("keyed")).await,
        "admin",
    );
    w.core
        .ext_agent_save(&w.owner, key_spec("keyed"))
        .await
        .unwrap();
    w.core
        .ext_agent_set_enabled(&people[0].1, "keyed", false)
        .await
        .unwrap();
}

#[tokio::test]
async fn only_the_owner_lets_their_own_claude_account_answer_in_the_chat() {
    let w = world().await;
    let exe = w
        .dir
        .path()
        .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(FAKE, &exe).unwrap();
    let mut claude = aai_extagent::presets::claude_code_subscription();
    claude.executable = exe.to_string_lossy().into_owned();
    w.core.ext_agent_save(&w.owner, claude).await.unwrap();
    let mut policy = w.core.org.get_company(w.company).await.unwrap().policy;
    policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
    let patch = CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    };
    w.core.org.update_company(w.company, patch).await.unwrap();
    let mut hire = NewEmployee::new(w.company, "Ada", "Writer", RoleKind::Specialist);
    hire.profile.tool_permissions = vec![PERM_EXTERNAL_AGENT.into(), PERM_CHANGE_FILES.into()];
    let ada = w.core.org.hire_employee(hire).await.unwrap().id;
    w.core
        .ext_agent_set_staffing(&w.owner, ada, Some("claude-code"))
        .await
        .unwrap();

    for (who, role) in [
        ("Ann", Role::Admin),
        ("Max", Role::Manager),
        ("Mia", Role::Member),
    ] {
        let p = w.person(who, role).await;
        not_the_owner(w.core.cli_chat_allow(&p, ada).await, who);
        refused(w.core.team_chat_allow(&p, ada).await, who);
    }
    assert_eq!(
        w.core.ext_agent_approvals().await.unwrap().len(),
        0,
        "nothing was asked for on the owner's account"
    );
    w.core.cli_chat_allow(&w.owner, ada).await.unwrap();
}

/// The owner's default reaches only hires the owner made or gave agent
/// apps: an admin hiring or granting does not put anyone on the owner's
/// sign-in (S136).
#[tokio::test]
async fn an_admins_hire_or_grant_never_reaches_the_owners_default() {
    let w = world().await;
    let admin = w.person("Ann", Role::Admin).await;
    let exe = w
        .dir
        .path()
        .join(format!("claude{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(FAKE, &exe).unwrap();
    let mut claude = aai_extagent::presets::claude_code_subscription();
    claude.executable = exe.to_string_lossy().into_owned();
    w.core.ext_agent_save(&w.owner, claude).await.unwrap();
    let mut policy = w.core.org.get_company(w.company).await.unwrap().policy;
    policy.allowed_tools.push(PERM_EXTERNAL_AGENT.into());
    let patch = CompanyPatch {
        policy: Some(policy),
        ..Default::default()
    };
    w.core.org.update_company(w.company, patch).await.unwrap();
    w.core
        .ext_agent_set_enabled(&w.owner, "claude-code", true)
        .await
        .unwrap();
    w.core
        .vendor_set_default(&w.owner, Some("claude-code"))
        .await
        .unwrap();
    let new = |name: &str, tools: Vec<String>| {
        let mut e = NewEmployee::new(w.company, name, "Developer", RoleKind::Specialist);
        e.profile.tool_permissions = tools;
        e
    };
    let may = || vec![PERM_EXTERNAL_AGENT.to_string()];

    let by_admin = w
        .core
        .admin_hire_employee(&admin, new("Ada", may()))
        .await
        .unwrap()
        .id;
    assert_eq!(w.core.ext_agent_staffing(by_admin).await.unwrap(), None);
    let plain = w
        .core
        .admin_hire_employee(&w.owner, new("Bob", vec![]))
        .await
        .unwrap()
        .id;
    w.core
        .extension_grant_set(&admin, w.company, Some(plain), PERM_EXTERNAL_AGENT, true)
        .await
        .unwrap();
    assert_eq!(w.core.ext_agent_staffing(plain).await.unwrap(), None);

    // The owner's own hire, or the owner's own grant, does reach it.
    let by_owner = w
        .core
        .admin_hire_employee(&w.owner, new("Cy", may()))
        .await
        .unwrap()
        .id;
    assert_eq!(
        w.core
            .ext_agent_staffing(by_owner)
            .await
            .unwrap()
            .as_deref(),
        Some("claude-code")
    );
    w.core
        .extension_grant_set(&w.owner, w.company, Some(plain), PERM_EXTERNAL_AGENT, true)
        .await
        .unwrap();
    assert_eq!(
        w.core.ext_agent_staffing(plain).await.unwrap().as_deref(),
        Some("claude-code")
    );
}

/// An API key only keeps a run off the owner's sign-in when the CLI is known
/// to ignore it; otherwise it may fall back to the owner's stored login, so
/// it is the owner's too (S138).
#[tokio::test]
async fn an_api_key_that_may_fall_back_to_the_owners_sign_in_is_the_owners() {
    let w = world().await;
    let admin = w.person("Ann", Role::Admin).await;
    let mut not_bare = key_spec("no-bare");
    not_bare.args.retain(|a| a != "--bare");
    let mut custom = spec("custom-key");
    custom.auth.mode = AuthMode::ApiKey;
    custom.auth.key = key_spec("custom-key").auth.key;
    custom.api_key_exposure_acknowledged = true;
    for s in [not_bare, custom] {
        let id = s.id.clone();
        not_the_owner(w.core.ext_agent_save(&admin, s.clone()).await, &id);
        w.core.ext_agent_save(&w.owner, s).await.unwrap();
        not_the_owner(w.core.ext_agent_set_enabled(&admin, &id, true).await, &id);
    }
    not_the_owners_key(
        w.core.ext_agent_save(&admin, key_spec("bare")).await,
        "admin",
    );
    w.core
        .ext_agent_save(&w.owner, key_spec("bare"))
        .await
        .unwrap();
}

/// Adding an app in API-key mode needs the owner's acknowledgement of what
/// the key exposes (the screen asks for it); without it the save is refused
/// for everyone, the owner included.
#[tokio::test]
async fn api_key_mode_is_saved_only_with_the_owners_acknowledgement() {
    let w = world().await;
    for preset in aai_extagent::presets::all()
        .into_iter()
        .filter(|p| p.auth.mode == AuthMode::ApiKey)
    {
        let id = preset.id.clone();
        let r = w.core.ext_agent_save(&w.owner, preset.clone()).await;
        assert!(
            matches!(&r, Err(CoreError::Invalid(why)) if why.contains("API-key mode needs the owner to acknowledge")),
            "{id}: {r:?}"
        );
        let mut acknowledged = preset;
        acknowledged.api_key_exposure_acknowledged = true;
        w.core.ext_agent_save(&w.owner, acknowledged).await.unwrap();
        assert!(w.core.ext_agent_status(&id).await.unwrap().saved, "{id}");
    }
}
