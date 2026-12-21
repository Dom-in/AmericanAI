//! What unattended work may read when nobody can be asked: each part of the
//! rule on its own, and that nothing false is recorded.

use super::{FOLDER, G, is_needs_human, setup};
use crate::grants::{
    ActionKind, ArgScope, Attendance, CallScope, CallStanding, GrantRequest, Outcome, RefusalKind,
};
use aai_core::RiskLevel;
use aai_core::id::EmployeeId;
use serde_json::json;

const NOBODY: Attendance = Attendance::Unattended {
    approver_reachable: false,
};

/// An ordinary read by an automation's employee: everything holds.
fn read(g: &G) -> GrantRequest {
    GrantRequest {
        attendance: NOBODY,
        standing: Some(CallStanding {
            policy_allows: true,
            always_ask: false,
            reads_workspace: true,
            reads_sensitive: false,
            origin_known: true,
        }),
        ..g.req(CallScope {
            company: g.company,
            employee: g.employee,
            tool: "fs.read".into(),
            action: ActionKind::Read,
            risk: RiskLevel::Low,
            arguments: json!({ "path": "notes.txt" }),
            working_folder: FOLDER.into(),
            summary: "read notes.txt".into(),
        })
    }
}

#[tokio::test]
async fn ordinary_reading_is_left_to_the_policy_and_nothing_is_recorded() {
    let g = setup().await;
    for tool in ["fs.read", "fs.list", "fs.search"] {
        let mut req = read(&g);
        req.call.tool = tool.into();
        let answer = g.p.evaluate(&req).await.unwrap();
        assert!(is_needs_human(&answer), "{tool}: {answer:?}");
    }
    assert!(g.audit_rows("grant.unattended_denied").await.is_empty());
    assert!(g.audit_rows("grant.use").await.is_empty());
}

#[tokio::test]
async fn every_part_of_the_rule_has_to_hold() {
    let g = setup().await;
    type Change = fn(&mut GrantRequest);
    let cases: Vec<(&str, Change)> = vec![
        ("nothing known about the call", |r| r.standing = None),
        ("the policy asks", |r| {
            r.standing.as_mut().unwrap().policy_allows = false
        }),
        ("always ask", |r| {
            r.standing.as_mut().unwrap().always_ask = true
        }),
        ("not only reading in the workspace", |r| {
            r.standing.as_mut().unwrap().reads_workspace = false
        }),
        ("may read credentials", |r| {
            r.standing.as_mut().unwrap().reads_sensitive = true
        }),
        ("origin not read", |r| {
            r.standing.as_mut().unwrap().origin_known = false
        }),
        ("delegated", |r| r.delegated_by = vec![EmployeeId::new()]),
        ("medium risk", |r| r.call.risk = RiskLevel::Medium),
        ("another action", |r| r.call.action = ActionKind::Write),
        ("the network", |r| r.call.action = ActionKind::Network),
        ("another tool", |r| r.call.tool = "task.get".into()),
        ("a tool with a similar name", |r| {
            r.call.tool = "fs.read_all".into()
        }),
    ];
    for (n, (what, change)) in cases.iter().enumerate() {
        let mut req = read(&g);
        change(&mut req);
        match g.p.evaluate(&req).await.unwrap() {
            Outcome::Refused { kind, .. } => {
                assert_eq!(kind, RefusalKind::NoApproverAvailable, "{what}")
            }
            other => panic!("{what}: {other:?}"),
        }
        let denied = g.audit_rows("grant.unattended_denied").await;
        assert_eq!(denied.len(), n + 1, "{what}");
    }
}

#[tokio::test]
async fn the_never_allowed_list_comes_first() {
    let g = setup().await;
    for action in [ActionKind::Permissions, ActionKind::SecurityPolicy] {
        let mut req = read(&g);
        req.call.action = action;
        match g.p.evaluate(&req).await.unwrap() {
            Outcome::Refused { kind, .. } => assert_eq!(kind, RefusalKind::HardRefused),
            other => panic!("{action:?}: {other:?}"),
        }
    }
    let mut format = read(&g);
    format.call.tool = "shell.run".into();
    format.call.action = ActionKind::Execute;
    format.call.arguments = json!({ "command": "format C: /q" });
    match g.p.evaluate(&format).await.unwrap() {
        Outcome::Refused { kind, .. } => assert_eq!(kind, RefusalKind::HardRefused),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_standing_permission_is_still_used_and_counted() {
    let g = setup().await;
    let req = read(&g);
    let grant =
        g.p.create_standing(&g.owner, &req.call, ArgScope::Exact, None, "")
            .await
            .unwrap();
    assert_eq!(
        g.p.evaluate(&req).await.unwrap(),
        Outcome::Allowed { grant_id: grant.id }
    );
    assert_eq!(g.p.get(grant.id).await.unwrap().use_count, 1);
    assert_eq!(g.audit_rows("grant.use").await.len(), 1);
}

#[tokio::test]
async fn work_somebody_can_answer_for_is_held_as_before() {
    let g = setup().await;
    for attendance in [
        Attendance::Attended,
        Attendance::Unattended {
            approver_reachable: true,
        },
    ] {
        for standing in [None, read(&g).standing] {
            let mut req = read(&g);
            req.attendance = attendance;
            req.standing = standing;
            req.call.tool = "web.fetch".into();
            req.call.action = ActionKind::Network;
            assert!(is_needs_human(&g.p.evaluate(&req).await.unwrap()));
        }
    }
}
