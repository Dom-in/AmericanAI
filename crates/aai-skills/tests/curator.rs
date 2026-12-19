//! Curator lifecycle and requirement checks through the service.

mod common;

use aai_security::Actor;
use aai_skills::{
    CuratorConfig, EnvState, HostProbe, LifecycleState, RequirementKind, ScopeSet, SkillError,
    SkillRef,
};
use chrono::{Duration, Utc};
use common::learned::owner;
use common::{Env, PackageSpec, env, install, write_package};

/// Installs `acme.tools` with skills `alpha`, `beta` and `gamma`, enabled globally.
async fn installed() -> Env {
    let e = env().await;
    let dir = write_package(
        &e.fixtures(),
        "pkg",
        &PackageSpec {
            skills: &[
                ("alpha", "", "Alpha."),
                ("beta", "", "Beta."),
                ("gamma", "", "Gamma."),
            ],
            ..PackageSpec::default()
        },
    );
    install(&e.svc, &dir).await;
    e
}

fn s(name: &str) -> SkillRef {
    SkillRef::new("acme.tools", name)
}

fn names(e: &[aai_skills::CuratorChange]) -> Vec<(&str, LifecycleState, LifecycleState)> {
    e.iter()
        .map(|c| (c.skill.name.as_str(), c.from, c.to))
        .collect()
}

async fn visible(e: &Env) -> Vec<String> {
    e.svc
        .effective_skills(&ScopeSet::global())
        .await
        .unwrap()
        .into_iter()
        .map(|x| x.info.skill.name)
        .collect()
}

#[tokio::test]
async fn plan_is_a_dry_run_and_apply_follows_it() {
    use LifecycleState::*;
    let e = installed().await;
    let owner = owner(&e).await;
    e.svc.load(&s("alpha"), Some("emp-1")).await.unwrap();
    e.svc
        .set_skill_pinned(&owner, &s("gamma"), true)
        .await
        .unwrap();
    let in_40_days = Utc::now() + Duration::days(40);

    // Recently loaded alpha stays; beta goes stale; pinned gamma is held.
    let plan = e
        .svc
        .curator_plan(CuratorConfig::default(), Utc::now())
        .await
        .unwrap();
    assert!(plan.changes.is_empty() && plan.held.is_empty());
    let plan = e
        .svc
        .curator_plan(CuratorConfig::default(), in_40_days)
        .await
        .unwrap();
    assert_eq!(
        names(&plan.changes),
        [("alpha", Active, Stale), ("beta", Active, Stale)]
    );
    assert_eq!(plan.held.len(), 1);
    assert_eq!(plan.held[0].held_because, "pinned");
    let upkeep = e.svc.skill_upkeep().await.unwrap();
    assert!(
        upkeep.iter().all(|u| u.lifecycle.state == Active),
        "planning wrote nothing"
    );
    let alpha = upkeep.iter().find(|u| u.skill.name == "alpha").unwrap();
    assert_eq!(alpha.times_loaded, 1);

    // Alpha is used after the plan was made: applying skips it with the reason.
    e.svc.load(&s("alpha"), Some("emp-2")).await.unwrap();
    let outcome = e
        .svc
        .apply_curator_plan(&Actor::System, &plan)
        .await
        .unwrap();
    assert_eq!(names(&outcome.applied), [("beta", Active, Stale)]);
    assert_eq!(outcome.skipped.len(), 1);
    assert!(outcome.skipped[0].held_because.contains("used after"));
    assert_eq!(
        e.svc.skill_lifecycle(&s("beta")).await.unwrap().state,
        Stale
    );
    assert_eq!(
        visible(&e).await,
        ["alpha", "beta", "gamma"],
        "stale skills are still served"
    );

    // Applying the same plan again changes nothing: states moved on.
    let again = e
        .svc
        .apply_curator_plan(&Actor::System, &plan)
        .await
        .unwrap();
    assert!(again.applied.is_empty());

    // Much later, stale beta is archived: hidden from agents, nothing deleted.
    let plan = e
        .svc
        .curator_plan(CuratorConfig::default(), Utc::now() + Duration::days(100))
        .await
        .unwrap();
    assert!(names(&plan.changes).contains(&("beta", Stale, Archived)));
    e.svc.apply_curator_plan(&owner, &plan).await.unwrap();
    assert_eq!(
        e.svc.skill_lifecycle(&s("beta")).await.unwrap().state,
        Archived
    );
    assert!(!visible(&e).await.contains(&"beta".to_string()));
    let err = e.svc.load(&s("beta"), None).await.unwrap_err();
    assert!(matches!(err, SkillError::NotAvailable(_)), "{err}");
    let err = e
        .svc
        .load_for(&ScopeSet::global(), "beta", None)
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::NotAvailable(_)), "{err}");
    assert_eq!(
        e.svc.skill_lifecycle(&s("gamma")).await.unwrap().state,
        Active,
        "pinned"
    );

    // Restore: visible again, idle clock restarted.
    let restored = e.svc.restore_skill(&owner, &s("beta")).await.unwrap();
    assert_eq!(restored.state, Active);
    assert!(restored.revived_at.is_some());
    assert!(visible(&e).await.contains(&"beta".to_string()));
    e.svc.load(&s("beta"), None).await.unwrap();
    let audit = e.svc.audit_log(Some("acme.tools"), 100).await.unwrap();
    assert!(
        audit
            .iter()
            .filter(|a| a.action == "skill_lifecycle_changed")
            .count()
            >= 4
    );
}

#[tokio::test]
async fn manual_changes_respect_pins_locks_and_actors() {
    let e = installed().await;
    let owner = owner(&e).await;
    let err = e
        .svc
        .archive_skill(&Actor::System, &s("alpha"), "x")
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::NotPermitted(_)), "{err}");
    let worker = Actor::Employee(aai_core::id::EmployeeId::new());
    let err = e
        .svc
        .set_skill_locked(&worker, &s("alpha"), true)
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::NotPermitted(_)), "{err}");
    let plan = e
        .svc
        .curator_plan(CuratorConfig::default(), Utc::now())
        .await
        .unwrap();
    let err = e.svc.apply_curator_plan(&worker, &plan).await.unwrap_err();
    assert!(matches!(err, SkillError::NotPermitted(_)), "{err}");

    e.svc
        .set_skill_pinned(&owner, &s("alpha"), true)
        .await
        .unwrap();
    let err = e
        .svc
        .archive_skill(&owner, &s("alpha"), "x")
        .await
        .unwrap_err();
    assert!(
        matches!(err, SkillError::Conflict(ref m) if m.contains("pinned")),
        "{err}"
    );

    e.svc
        .archive_skill(&owner, &s("beta"), "not needed")
        .await
        .unwrap();
    e.svc
        .set_skill_locked(&owner, &s("beta"), true)
        .await
        .unwrap();
    let err = e.svc.restore_skill(&owner, &s("beta")).await.unwrap_err();
    assert!(
        matches!(err, SkillError::Conflict(ref m) if m.contains("locked")),
        "{err}"
    );
    let err = e.svc.restore_skill(&owner, &s("gamma")).await.unwrap_err();
    assert!(
        matches!(err, SkillError::Conflict(ref m) if m.contains("already active")),
        "{err}"
    );
    let err = e
        .svc
        .archive_skill(&owner, &s("missing"), "x")
        .await
        .unwrap_err();
    assert!(matches!(err, SkillError::Conflict(_)), "{err}");

    // Locked and pinned skills are held by the curator however idle they are.
    let plan = e
        .svc
        .curator_plan(CuratorConfig::default(), Utc::now() + Duration::days(400))
        .await
        .unwrap();
    let changed: Vec<_> = plan.changes.iter().map(|c| c.skill.name.as_str()).collect();
    assert_eq!(changed, ["gamma"]);
    assert_eq!(
        plan.held.len(),
        1,
        "alpha pinned; beta archived needs no change"
    );

    // A hand-made plan cannot smuggle in transitions the curator never makes.
    let mut forged = plan.clone();
    forged.changes[0].to = LifecycleState::Archived;
    let err = e.svc.apply_curator_plan(&owner, &forged).await.unwrap_err();
    assert!(matches!(err, SkillError::Invalid(_)), "{err}");
    let bad = CuratorConfig {
        stale_after_days: 5,
        archive_after_days: 5,
    };
    assert!(e.svc.curator_plan(bad, Utc::now()).await.is_err());

    // Pinning after the plan was made is honoured when applying.
    e.svc
        .set_skill_pinned(&owner, &s("gamma"), true)
        .await
        .unwrap();
    let outcome = e.svc.apply_curator_plan(&owner, &plan).await.unwrap();
    assert!(outcome.applied.is_empty());
    assert!(outcome.skipped[0].held_because.contains("pinned"));

    // Uninstalling removes the lifecycle rows with the package.
    e.svc.uninstall("acme.tools").await.unwrap();
    assert!(e.svc.skill_upkeep().await.unwrap().is_empty());
}

struct Host;
impl HostProbe for Host {
    fn os(&self) -> String {
        "windows".into()
    }
    fn has_program(&self, name: &str) -> bool {
        name == "git"
    }
    fn env_state(&self, name: &str) -> EnvState {
        if name == "PRESENT" {
            EnvState::Set
        } else {
            EnvState::Missing
        }
    }
}

#[tokio::test]
async fn requirements_are_checked_with_reasons() {
    let e = env().await;
    let dir = e.fixtures().join("needs");
    common::write_skill(
        &e.fixtures(),
        "needs",
        "Use when you need tools.",
        "metadata:\n  requires-bins: \"git rg\"\n  requires-env: \"PRESENT ABSENT\"\n  requires-os: \"linux\"\n",
        "Body.",
    );
    let plain = common::write_skill(&e.fixtures(), "plain", "Use for anything.", "", "Body.");
    install(&e.svc, &dir).await;
    install(&e.svc, &plain).await;
    let needs = SkillRef::new("local.needs", "needs");
    let report = e.svc.check_skill_requirements(&needs, &Host).await.unwrap();
    assert!(!report.satisfied);
    let unmet: Vec<_> = report
        .unmet
        .iter()
        .map(|u| (u.kind, u.name.as_str()))
        .collect();
    assert_eq!(
        unmet,
        [
            (RequirementKind::Os, "windows"),
            (RequirementKind::Program, "rg"),
            (RequirementKind::EnvVar, "ABSENT"),
        ]
    );
    assert!(report.unmet.iter().all(|u| !u.reason.is_empty()));
    let all = e
        .svc
        .check_requirements_for(&ScopeSet::global(), &Host)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    let plain_report = all.iter().find(|(s, _)| s.name == "plain").unwrap();
    assert!(plain_report.1.satisfied);
    let err = e
        .svc
        .check_skill_requirements(&SkillRef::new("local.needs", "nope"), &Host)
        .await;
    assert!(err.is_err());
}
