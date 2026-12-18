//! Shared fixtures for the skill-proposal tests.
#![allow(dead_code)]

use crate::common::Env;
use aai_security::{Actor, MemoryKeyProvider, SecurityService};
use aai_skills::{
    Permissions, ProposalApproval, ProposalSource, ProposalStep, Requirements, ScopeSet,
};
use std::sync::Arc;

pub async fn owner(e: &Env) -> Actor {
    let security = SecurityService::new(
        e.db.clone(),
        e.bus.clone(),
        Arc::new(MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    authority.start_unlocked_session().await.unwrap().0.actor()
}

pub fn source(worker: &str, source_ref: &str) -> ProposalSource {
    ProposalSource {
        company_id: "company-1".into(),
        employee_id: worker.into(),
        task_id: "task-1".into(),
        source_ref: source_ref.into(),
        task_title: "Prepare the weekly report".into(),
        summary: "Collected the numbers and wrote the weekly report.".into(),
        steps: vec![
            ProposalStep {
                action: "Read last week's figures".into(),
                tool: Some("fs.read".into()),
                outcome: Some("figures found".into()),
            },
            ProposalStep {
                action: "Post the report".into(),
                tool: Some("http.post".into()),
                outcome: None,
            },
        ],
        evidence: vec!["Totals match the ledger".into()],
        permissions: Permissions {
            tools: ["fs.read".to_string(), "fs.write".to_string()].into(),
            ..Permissions::none()
        },
        requirements: Requirements::default(),
        suggested_name: None,
    }
}

pub const NAME: &str = "prepare-the-weekly-report";

pub fn employee_scope(employee: &str) -> ScopeSet {
    ScopeSet::for_employee("company-1", vec![], employee)
}

pub fn approval(revision: i64) -> ProposalApproval {
    ProposalApproval {
        revision,
        ..ProposalApproval::default()
    }
}
