//! The app's tool grant check with install pre-approvals in front: the exact
//! pre-approved command by the assigned employee runs once, its result closes
//! the request, and everything else goes to the grant policy as before.
//! Nothing is installed: the command's result is handed in, and the verify
//! probe is scripted.

use super::gate::GRANT_PREFIX;
use crate::AppCore;
use aai_core::RiskLevel;
use aai_core::id::{EmployeeId, RunId};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_projectkit::Prober;
use aai_projectkit::install::{Assignee, InstallState, recipe_for};
use aai_projectkit::prereq::ProbeOutcome;
use aai_tools::{Attendance, GrantAction, GrantAnswer, GrantCall, GrantRefusal, ToolResult};
use async_trait::async_trait;
use chrono::Utc;
use serde_json::{Value, json};
use std::sync::Arc;

/// rustc answers with a version: the install "worked".
struct Installed;

#[async_trait]
impl Prober for Installed {
    async fn probe(&self, program: &'static str, _args: &'static [&'static str]) -> ProbeOutcome {
        match program {
            "rustc" | "cargo" => ProbeOutcome::Ran {
                ok: true,
                text: "rustc 1.100.1 (aaaaaaaaa 2026-11-01)".into(),
            },
            _ => ProbeOutcome::NotFound,
        }
    }
}

struct T {
    core: AppCore,
    company: aai_core::id::CompanyId,
    boss: EmployeeId,
}

async fn setup(dir: &std::path::Path) -> T {
    let core = AppCore::open_in_memory_at(&dir.join("ws")).await.unwrap();
    core.project_setup.prober.set(Arc::new(Installed));
    let company = core
        .org
        .create_company(installing_company())
        .await
        .unwrap()
        .id;
    let mut boss = NewEmployee::new(company, "Ceo Cat", "CEO", RoleKind::Ceo);
    boss.profile.tool_permissions = vec!["shell.run".into(), "shell.unrestricted".into()];
    let boss = core.org.hire_employee(boss).await.unwrap().id;
    T {
        core,
        company,
        boss,
    }
}

impl T {
    async fn request(&self) -> uuid::Uuid {
        let authority = self.core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let owner = authority.start_unlocked_session().await.unwrap().0.actor();
        self.core
            .project_setup
            .install
            .request_install(
                "rust",
                self.company,
                Assignee::Boss,
                false,
                &owner,
                Utc::now(),
            )
            .await
            .unwrap()
            .request_id
    }

    fn call(&self, employee: EmployeeId, arguments: Value) -> GrantCall {
        GrantCall {
            company: Some(self.company),
            employee,
            run: RunId::new(),
            tool: "shell.run".into(),
            action: GrantAction::Execute,
            goes_online: false,
            risk: RiskLevel::High,
            arguments,
            working_folder: "C:\\work".into(),
            summary: "run winget".into(),
            delegated_by: vec![],
            attendance: Attendance::Unattended {
                approver_reachable: false,
            },
            standing: None,
        }
    }
}

fn finished(exit_code: i32) -> ToolResult {
    serde_json::from_value(json!({
        "invocation_id": uuid::Uuid::now_v7(),
        "tool": "shell.run",
        "status": "success",
        "content": "Successfully installed",
        "data": {"exit_code": exit_code},
        "files_modified": [],
        "untrusted": true,
        "truncated": false,
        "error": null,
        "approval_id": null,
        "duration_ms": 5
    }))
    .unwrap()
}

#[tokio::test]
async fn the_pre_approved_command_runs_once_and_closes_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let t = setup(dir.path()).await;
    let request = t.request().await;
    let args = recipe_for("rust").unwrap().shell_run_args(false);
    let grants = t.core.grant_check.clone();

    // Another employee, other arguments: not covered.
    let other = t.call(EmployeeId::new(), args.clone());
    assert!(!matches!(
        grants.check(&other).await.unwrap(),
        GrantAnswer::Allowed { .. }
    ));
    let mut flag = args.clone();
    flag["args"].as_array_mut().unwrap().push(json!("--force"));
    let extra = t.call(t.boss, flag);
    assert!(!matches!(
        grants.check(&extra).await.unwrap(),
        GrantAnswer::Allowed { .. }
    ));

    // The exact command by the assigned employee runs, even unattended:
    // the owner already approved it.
    let call = t.call(t.boss, args.clone());
    let grant_id = match grants.check(&call).await.unwrap() {
        GrantAnswer::Allowed { grant_id } => grant_id,
        other => panic!("expected the pre-approval, got {other:?}"),
    };
    assert_eq!(grant_id, format!("{GRANT_PREFIX}{request}"));
    // One use only: a second identical call is the policy's to decide.
    assert!(!matches!(
        grants.check(&call).await.unwrap(),
        GrantAnswer::Allowed { .. }
    ));

    grants.call_finished(&grant_id, &finished(0)).await;
    let status = t
        .core
        .prereqs_install_status(&request.to_string())
        .await
        .unwrap();
    assert_eq!(status.state, InstallState::Installed, "{status:?}");
}

#[tokio::test]
async fn a_failed_command_fails_the_request_and_refusals_still_win() {
    let dir = tempfile::tempdir().unwrap();
    let t = setup(dir.path()).await;
    let request = t.request().await;
    let args = recipe_for("rust").unwrap().shell_run_args(false);
    let grants = t.core.grant_check.clone();

    // A critical call never uses up the pre-approval.
    let mut critical = t.call(t.boss, args.clone());
    critical.risk = RiskLevel::Critical;
    assert!(!matches!(
        grants.check(&critical).await.unwrap(),
        GrantAnswer::Allowed { .. }
    ));

    let grant_id = match grants.check(&t.call(t.boss, args)).await.unwrap() {
        GrantAnswer::Allowed { grant_id } => grant_id,
        other => panic!("expected the pre-approval, got {other:?}"),
    };
    grants.call_finished(&grant_id, &finished(1)).await;
    let status = t
        .core
        .prereqs_install_status(&request.to_string())
        .await
        .unwrap();
    assert_eq!(status.state, InstallState::Failed, "{status:?}");

    // The hard-refused list applies in front of everything.
    let wipe = t.call(t.boss, json!({"command": "format c:"}));
    assert!(matches!(
        grants.check(&wipe).await.unwrap(),
        GrantAnswer::Refused {
            kind: GrantRefusal::HardRefused,
            ..
        }
    ));
}

/// winget is not on the command allowlist: the owner must let the company
/// grant `shell.unrestricted` before anyone can run an install.
fn installing_company() -> NewCompany {
    let mut c = NewCompany::named("Studio");
    c.policy.allowed_tools.push("shell.unrestricted".into());
    c
}
