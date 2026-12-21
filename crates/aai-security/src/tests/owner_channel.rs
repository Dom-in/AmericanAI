//! The owner's paired phone: one decision, below Critical, then the session ends.

use super::env;
use crate::actor::{ActorKind, AuthStrength};
use crate::approvals::{ApproverRequirement, HeldAction, Verdict};
use crate::audit::{AuditOutcome, AuditQuery};
use crate::authz::{Action, Resource};
use crate::error::SecurityError;
use aai_core::RiskLevel;
use aai_core::id::{CompanyId, EmployeeId, RunId};

const SENDER: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn held(risk: RiskLevel) -> HeldAction {
    HeldAction {
        kind: "tool_call".into(),
        id: uuid::Uuid::now_v7().to_string(),
        company: Some(CompanyId::new()),
        risk,
        requires: ApproverRequirement::ByRisk,
        requested_by: Some(EmployeeId::new()),
        summary: "cargo test".into(),
    }
}

#[tokio::test]
async fn the_phone_decides_below_critical_for_the_owner_and_is_audited() {
    let e = env().await;
    let (owner, _session, _) = e.locked_owner().await;
    let phone = e
        .authority
        .owner_channel_actor("telegram", SENDER)
        .await
        .unwrap();
    let human = phone.human().expect("a human actor");
    assert_eq!(human.user_id(), owner.id);
    assert_eq!(human.auth(), AuthStrength::PairedChannel);

    let d = e
        .svc
        .decide_approval(
            &phone,
            &held(RiskLevel::Medium),
            Verdict::Approve,
            Some("from telegram"),
        )
        .await
        .unwrap();
    assert_eq!(d.user_id(), owner.id);
    e.svc
        .decide_approval(&phone, &held(RiskLevel::Critical), Verdict::Deny, None)
        .await
        .unwrap();

    let rows = e
        .svc
        .audit()
        .query(&AuditQuery {
            action: Some("auth.owner_channel_session".into()),
            ..Default::default()
        })
        .await
        .unwrap()
        .entries;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].actor.kind(), ActorKind::Human);
    assert_eq!(rows[0].outcome, AuditOutcome::Allowed);
    assert_eq!(rows[0].details["channel"], "telegram");
    assert_eq!(rows[0].details["sender_hash"], SENDER);

    // Ended: the same actor can no longer decide anything.
    e.authority.end_owner_channel_actor(&phone).await.unwrap();
    assert!(
        e.svc
            .decide_approval(&phone, &held(RiskLevel::Low), Verdict::Deny, None)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_decision_from_discord_has_the_phone_s_limits() {
    let e = env().await;
    e.locked_owner().await;
    let discord = e
        .authority
        .owner_channel_actor("discord", SENDER)
        .await
        .unwrap();
    assert_eq!(discord.human().unwrap().auth(), AuthStrength::PairedChannel);
    e.svc
        .decide_approval(&discord, &held(RiskLevel::Low), Verdict::Approve, None)
        .await
        .unwrap();
    assert!(matches!(
        e.svc
            .decide_approval(&discord, &held(RiskLevel::Critical), Verdict::Approve, None)
            .await,
        Err(SecurityError::Denied(_))
    ));
    for action in [
        Action::TaskCreate,
        Action::SettingsChange,
        Action::DevicePair,
    ] {
        let got = e.svc.require(&discord, action, &Resource::Policy).await;
        assert!(got.is_err(), "{action:?}");
    }
    assert!(
        e.authority
            .owner_channel_actor("slack", SENDER)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn the_phone_cannot_approve_critical_or_touch_anything_else() {
    let e = env().await;
    e.locked_owner().await;
    let phone = e
        .authority
        .owner_channel_actor("telegram", SENDER)
        .await
        .unwrap();
    assert!(matches!(
        e.svc
            .decide_approval(&phone, &held(RiskLevel::Critical), Verdict::Approve, None)
            .await,
        Err(SecurityError::Denied(_))
    ));
    for action in [
        Action::PolicyChange,
        Action::AppLockChange,
        Action::EmergencyResume,
        Action::UserManage,
        Action::SettingsChange,
        Action::DevicePair,
    ] {
        assert!(
            e.svc
                .require(&phone, action, &Resource::Policy)
                .await
                .is_err(),
            "{action:?} must stay at the desk"
        );
    }
    // Stopping is never blocked.
    e.svc
        .require(&phone, Action::EmergencyStop, &Resource::Policy)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_phone_cannot_rewind_runs_or_restore_files_and_the_refusal_is_audited() {
    let e = env().await;
    e.locked_owner().await;
    let phone = e
        .authority
        .owner_channel_actor("telegram", SENDER)
        .await
        .unwrap();
    let run = RunId::new();
    let resource = Resource::Run {
        company: Some(CompanyId::new()),
        run: Some(run),
    };
    for action in [
        Action::RunRewind,
        Action::FilesRestore,
        Action::RunNote,
        Action::EmployeeMessage,
    ] {
        assert!(
            matches!(
                e.svc.require(&phone, action, &resource).await,
                Err(SecurityError::Denied(_))
            ),
            "{action:?} must stay at the desk"
        );
        let q = AuditQuery {
            action: Some(action.as_str().into()),
            outcome: Some(AuditOutcome::Denied),
            run_id: Some(run),
            ..Default::default()
        };
        assert_eq!(
            e.svc.audit().query(&q).await.unwrap().entries.len(),
            1,
            "{action:?}"
        );
    }
}

#[tokio::test]
async fn bad_input_and_desk_sessions_are_refused() {
    let e = env().await;
    // No owner yet.
    assert!(
        e.authority
            .owner_channel_actor("telegram", SENDER)
            .await
            .is_err()
    );
    let (_, desk, token) = e.locked_owner().await;
    for (channel, sender) in [
        ("sms", SENDER),
        ("telegram", ""),
        ("telegram", "not-hex"),
        ("telegram", &"a".repeat(200)),
    ] {
        assert!(matches!(
            e.authority.owner_channel_actor(channel, sender).await,
            Err(SecurityError::Invalid(_))
        ));
    }
    // The desk session cannot be ended through the phone path.
    assert!(
        e.authority
            .end_owner_channel_actor(&desk.actor())
            .await
            .is_err()
    );
    assert!(e.authority.authenticate(&token).await.is_ok());
}

#[tokio::test]
async fn a_chat_service_may_ask_and_create_but_decides_and_changes_nothing_else() {
    let e = env().await;
    let (owner, _, _) = e.locked_owner().await;
    // A phone is not a chat service. (A decision from Discord takes
    // `owner_channel_actor`, below Critical like a phone's; a command never does.)
    assert!(
        e.authority
            .owner_chat_actor("telegram", SENDER)
            .await
            .is_err()
    );
    assert!(e.authority.owner_chat_actor("discord", "x").await.is_err());

    let chat = e
        .authority
        .owner_chat_actor("discord", SENDER)
        .await
        .unwrap();
    let human = chat.human().expect("a human actor");
    assert_eq!(human.user_id(), owner.id);
    assert_eq!(human.auth(), AuthStrength::PairedChat);

    let company = CompanyId::new();
    let may = [
        Action::TaskView,
        Action::TaskCreate,
        Action::EmployeeMessage,
        Action::WorkPause,
        Action::EmergencyStop,
    ];
    for action in Action::ALL {
        let got = e
            .svc
            .require(&chat, action, &Resource::Company(company))
            .await;
        assert_eq!(got.is_ok(), may.contains(&action), "{action:?}: {got:?}");
    }
    for verdict in [Verdict::Approve, Verdict::Deny] {
        for risk in [RiskLevel::Low, RiskLevel::Critical] {
            assert!(
                e.svc
                    .decide_approval(&chat, &held(risk), verdict, None)
                    .await
                    .is_err(),
                "{risk:?}"
            );
        }
    }

    // Ended after its one command.
    e.authority.end_owner_channel_actor(&chat).await.unwrap();
    let after = e
        .svc
        .require(&chat, Action::TaskView, &Resource::Company(company))
        .await;
    assert!(after.is_err());
}
