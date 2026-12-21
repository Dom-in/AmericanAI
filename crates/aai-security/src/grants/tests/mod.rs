//! Tests of scoped grants and hard limits, including bypass attempts.

mod create;
mod day;
mod evaluate;
mod pure;
mod suggest;
mod unattended;

use super::GrantPolicy;
use super::types::{ActionKind, Attendance, CallScope, GrantRequest, Outcome};
use crate::actor::Actor;
use crate::audit::{AuditQuery, AuditRecord};
use crate::roles::{CompanyScope, Role};
use crate::tests::{Env, env};
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId, RunId};
use serde_json::json;

pub(super) const FOLDER: &str =
    r"C:\Users\o\AppData\Roaming\com.americanai.desktop\workspaces\acme";

pub(super) struct G {
    pub e: Env,
    pub p: GrantPolicy,
    pub owner: Actor,
    pub company: CompanyId,
    pub employee: EmployeeId,
    pub run: RunId,
}

pub(super) async fn setup() -> G {
    let e = env().await;
    let (_, session, _) = e.locked_owner().await;
    let p = GrantPolicy::new(e.svc.clone());
    G {
        owner: session.actor(),
        p,
        e,
        company: CompanyId::new(),
        employee: EmployeeId::new(),
        run: RunId::new(),
    }
}

impl G {
    /// `cargo test` in the workspace: medium-risk execute.
    pub fn call(&self) -> CallScope {
        CallScope {
            company: self.company,
            employee: self.employee,
            tool: "shell.run".into(),
            action: ActionKind::Execute,
            risk: RiskLevel::Medium,
            arguments: json!({ "command": "cargo test", "timeout_secs": 600 }),
            working_folder: FOLDER.into(),
            summary: "Run cargo test".into(),
        }
    }

    pub fn req(&self, call: CallScope) -> GrantRequest {
        GrantRequest {
            call,
            run: self.run,
            delegated_by: vec![],
            attendance: Attendance::Attended,
            standing: None,
        }
    }

    pub async fn eval(&self, call: CallScope) -> Outcome {
        self.p.evaluate(&self.req(call)).await.expect("evaluate")
    }

    pub async fn user(&self, name: &str, role: Role) -> Actor {
        let scope = if role.is_installation_wide() {
            CompanyScope::All
        } else {
            CompanyScope::only([self.company])
        };
        let u = self.e.add_user(&self.owner, name, role, scope).await;
        self.e.login(&u).await.0.actor()
    }

    pub async fn audit_rows(&self, action: &str) -> Vec<AuditRecord> {
        self.e
            .svc
            .audit()
            .query(&AuditQuery {
                action: Some(action.into()),
                limit: Some(500),
                ..Default::default()
            })
            .await
            .expect("audit query")
            .entries
    }

    pub async fn grant_rows(&self) -> i64 {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM security_grants")
            .fetch_one(self.e.db.pool())
            .await
            .expect("count");
        n
    }
}

pub(super) fn is_needs_human(o: &Outcome) -> bool {
    matches!(o, Outcome::NeedsHuman { .. })
}
