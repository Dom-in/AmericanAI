//! The tool gatekeeper's grant check ([`aai_tools::GrantCheck`]) over the
//! security crate's [`GrantPolicy`]: standing and per-run approvals are
//! consulted before the approval policy, and the fixed hard-refused list
//! applies to every call, approved or not. See
//! `crates/aai-security/src/grants/WIRING.md`.

use aai_core::id::{CompanyId, RunId};
use aai_security::Actor;
use aai_security::grants::{
    ActionKind, Attendance, CallScope, CallStanding, GrantPolicy, GrantRequest, Outcome,
    RefusalKind, hard_refusal,
};
use aai_tools::{GrantAction, GrantAnswer, GrantCall, GrantCheck, GrantRefusal};
use async_trait::async_trait;

#[derive(Clone)]
pub struct PolicyGrants {
    policy: GrantPolicy,
}

impl PolicyGrants {
    pub fn new(policy: GrantPolicy) -> Self {
        Self { policy }
    }
}

fn action(a: GrantAction) -> ActionKind {
    match a {
        GrantAction::Read => ActionKind::Read,
        GrantAction::Write => ActionKind::Write,
        GrantAction::Delete => ActionKind::Delete,
        GrantAction::Execute => ActionKind::Execute,
        GrantAction::Network => ActionKind::Network,
        GrantAction::Install => ActionKind::Install,
        GrantAction::Publish => ActionKind::Publish,
    }
}

fn attendance(a: aai_tools::Attendance) -> Attendance {
    match a {
        aai_tools::Attendance::Attended => Attendance::Attended,
        aai_tools::Attendance::Unattended { approver_reachable } => {
            Attendance::Unattended { approver_reachable }
        }
    }
}

fn standing(s: aai_tools::CallStanding) -> CallStanding {
    CallStanding {
        policy_allows: s.policy_allows,
        always_ask: s.always_ask,
        reads_workspace: s.reads_workspace,
        reads_sensitive: s.reads_sensitive,
        origin_known: s.origin_known,
    }
}

fn scope(call: &GrantCall, company: CompanyId) -> CallScope {
    CallScope {
        company,
        employee: call.employee,
        tool: call.tool.clone(),
        action: action(call.action),
        risk: call.risk,
        arguments: call.arguments.clone(),
        working_folder: call.working_folder.clone(),
        summary: call.summary.clone(),
    }
}

impl PolicyGrants {
    /// `uses`: count and audit the use of a grant, or only look.
    async fn answer(&self, call: &GrantCall, uses: bool) -> Result<GrantAnswer, String> {
        // Grants are per company: work that belongs to none gets no grant,
        // but the hard-refused list still applies.
        let Some(company) = call.company else {
            if let Some(reason) = self.hard_refusal(call) {
                return Ok(GrantAnswer::Refused {
                    kind: GrantRefusal::HardRefused,
                    reason,
                });
            }
            return Ok(GrantAnswer::NeedsHuman {
                reason: "this work belongs to no company, so no standing approval applies".into(),
            });
        };
        let request = GrantRequest {
            call: scope(call, company),
            run: call.run,
            delegated_by: call.delegated_by.clone(),
            attendance: attendance(call.attendance),
            standing: call.standing.map(standing),
        };
        let outcome = if uses {
            self.policy.evaluate(&request).await
        } else {
            self.policy.look(&request).await
        }
        .map_err(|e| e.to_string())?;
        Ok(match outcome {
            Outcome::Allowed { grant_id } => GrantAnswer::Allowed {
                grant_id: grant_id.to_string(),
            },
            Outcome::NeedsHuman { reason } => GrantAnswer::NeedsHuman { reason },
            Outcome::Refused { kind, reason } => GrantAnswer::Refused {
                kind: match kind {
                    RefusalKind::HardRefused => GrantRefusal::HardRefused,
                    RefusalKind::NoApproverAvailable => GrantRefusal::NoApproverAvailable,
                    RefusalKind::InvalidRequest => GrantRefusal::InvalidRequest,
                },
                reason,
            },
        })
    }
}

#[async_trait]
impl GrantCheck for PolicyGrants {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.answer(call, true).await
    }

    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.answer(call, false).await
    }

    fn hard_refusal(&self, call: &GrantCall) -> Option<String> {
        // The list does not depend on the company: without one, a throwaway id
        // fills the field (it is neither stored nor compared).
        let company = call.company.unwrap_or_default();
        hard_refusal(&scope(call, company), self.policy.app_data_dir())
            .map(|h| h.description.to_string())
    }

    async fn run_ended(&self, run: RunId) {
        if let Err(e) = self.policy.end_run(&Actor::System, run).await {
            tracing::error!(run = %run, error = %e, "could not end the run's grants");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aai_core::id::EmployeeId;
    use aai_core::{EventBus, RiskLevel};
    use aai_security::grants::ArgScope;
    use aai_security::{MemoryKeyProvider, SecurityService};
    use aai_storage::Db;
    use serde_json::json;
    use std::sync::Arc;

    const FOLDER: &str = r"C:\Users\o\AppData\Roaming\com.americanai.desktop\workspaces\acme";

    struct T {
        policy: GrantPolicy,
        grants: PolicyGrants,
        owner: Actor,
        company: CompanyId,
        employee: EmployeeId,
        run: RunId,
    }

    async fn setup() -> T {
        let db = Db::open_in_memory().await.unwrap();
        let svc = SecurityService::new(db, EventBus::new(16), Arc::new(MemoryKeyProvider::new()));
        let authority = svc.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        let owner = authority.start_unlocked_session().await.unwrap().0.actor();
        let policy = GrantPolicy::new(svc);
        T {
            grants: PolicyGrants::new(policy.clone()),
            policy,
            owner,
            company: CompanyId::new(),
            employee: EmployeeId::new(),
            run: RunId::new(),
        }
    }

    impl T {
        fn call(&self, command: &str) -> GrantCall {
            GrantCall {
                company: Some(self.company),
                employee: self.employee,
                run: self.run,
                tool: "shell.run".into(),
                action: GrantAction::Execute,
                goes_online: false,
                risk: RiskLevel::Medium,
                arguments: json!({ "command": command }),
                working_folder: FOLDER.into(),
                summary: format!("Run {command}"),
                delegated_by: vec![],
                attendance: aai_tools::Attendance::Attended,
                standing: None,
            }
        }
    }

    #[tokio::test]
    async fn without_a_grant_the_approval_policy_decides() {
        let t = setup().await;
        let answer = t.grants.check(&t.call("cargo test")).await.unwrap();
        assert!(
            matches!(answer, GrantAnswer::NeedsHuman { .. }),
            "{answer:?}"
        );
    }

    #[tokio::test]
    async fn a_standing_grant_covers_the_same_call_only() {
        let t = setup().await;
        let call = t.call("cargo test");
        t.policy
            .create_standing(
                &t.owner,
                &scope(&call, t.company),
                ArgScope::Exact,
                Some(30),
                "tests",
            )
            .await
            .unwrap();

        let answer = t.grants.check(&call).await.unwrap();
        assert!(matches!(answer, GrantAnswer::Allowed { .. }), "{answer:?}");
        // Other arguments are not covered.
        let other = t.grants.check(&t.call("cargo publish")).await.unwrap();
        assert!(matches!(other, GrantAnswer::NeedsHuman { .. }), "{other:?}");
    }

    #[tokio::test]
    async fn a_run_grant_ends_with_the_run() {
        let t = setup().await;
        let call = t.call("cargo test");
        t.policy
            .allow_for_run(
                &t.owner,
                &scope(&call, t.company),
                t.run,
                ArgScope::Exact,
                "this run",
            )
            .await
            .unwrap();
        assert!(matches!(
            t.grants.check(&call).await.unwrap(),
            GrantAnswer::Allowed { .. }
        ));

        t.grants.run_ended(t.run).await;

        let answer = t.grants.check(&call).await.unwrap();
        assert!(
            matches!(answer, GrantAnswer::NeedsHuman { .. }),
            "{answer:?}"
        );
    }

    #[tokio::test]
    async fn hard_refused_calls_are_refused_with_or_without_a_company() {
        let t = setup().await;
        let mut call = t.call("format c:");
        let answer = t.grants.check(&call).await.unwrap();
        assert!(
            matches!(
                answer,
                GrantAnswer::Refused {
                    kind: GrantRefusal::HardRefused,
                    ..
                }
            ),
            "{answer:?}"
        );
        assert!(t.grants.hard_refusal(&call).is_some());

        call.company = None;
        let answer = t.grants.check(&call).await.unwrap();
        assert!(
            matches!(
                answer,
                GrantAnswer::Refused {
                    kind: GrantRefusal::HardRefused,
                    ..
                }
            ),
            "{answer:?}"
        );
        assert!(t.grants.hard_refusal(&t.call("cargo test")).is_none());
    }

    #[tokio::test]
    async fn work_without_a_company_gets_no_grant() {
        let t = setup().await;
        let mut call = t.call("cargo test");
        t.policy
            .create_standing(
                &t.owner,
                &scope(&call, t.company),
                ArgScope::Exact,
                Some(30),
                "tests",
            )
            .await
            .unwrap();
        call.company = None;
        let answer = t.grants.check(&call).await.unwrap();
        assert!(
            matches!(answer, GrantAnswer::NeedsHuman { .. }),
            "{answer:?}"
        );
    }

    #[tokio::test]
    async fn unattended_work_with_no_approver_is_refused_not_held() {
        let t = setup().await;
        let mut call = t.call("cargo test");
        call.attendance = aai_tools::Attendance::Unattended {
            approver_reachable: false,
        };
        let answer = t.grants.check(&call).await.unwrap();
        assert!(
            matches!(
                answer,
                GrantAnswer::Refused {
                    kind: GrantRefusal::NoApproverAvailable,
                    ..
                }
            ),
            "{answer:?}"
        );
    }

    #[tokio::test]
    async fn in_the_real_layout_workspace_work_passes_and_the_database_is_refused() {
        let t = setup().await;
        let data = r"C:\Users\o\AppData\Roaming\com.americanai.desktop";
        let grants = PolicyGrants::new(t.policy.clone().with_app_data_dir(data));
        let mut write = t.call("unused");
        write.tool = "fs.write".into();
        write.action = GrantAction::Write;
        write.arguments = json!({ "path": "notes.md", "content": "x" });
        assert!(
            grants.hard_refusal(&write).is_none(),
            "a workspace write is ordinary work"
        );

        let mut escape = write.clone();
        escape.tool = "fs.delete".into();
        escape.action = GrantAction::Delete;
        escape.arguments = json!({ "path": "../../americanai.db" });
        assert!(
            grants.hard_refusal(&escape).is_some(),
            "the app database is protected"
        );
    }
}
