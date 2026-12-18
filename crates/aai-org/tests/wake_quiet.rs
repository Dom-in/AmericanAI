//! Wake rules (merging, mentions, cooldown, concurrency) and quiet-run thresholds.

mod common;

use aai_core::id::{EmployeeId, TaskId};
use aai_org::{
    Admission, CompanyPolicy, NotWoken, OrgError, QuietLevel, QuietThresholds, RoleKind,
    WakeRequest, WakeRules, WakeTrigger, admit, coalesce_wakes,
};
use aai_security::Actor;
use chrono::{DateTime, Duration, TimeZone, Utc};
use common::{Harness, human_owner};

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 18, 9, 0, 0).unwrap()
}

fn req(e: EmployeeId, task: Option<TaskId>, trigger: WakeTrigger, secs: i64) -> WakeRequest {
    WakeRequest {
        employee_id: e,
        task_id: task,
        trigger,
        requested_at: t0() + Duration::seconds(secs),
    }
}

#[test]
fn defaults_are_strict() {
    let r = WakeRules::default();
    assert!(!r.timer_enabled, "timer wake-ups are off by default");
    assert_eq!(r.max_concurrent_runs, 1);
    assert!(r.validate().is_ok());
    assert!(!r.wakes_on(WakeTrigger::Timer));
    assert!(!r.wakes_on(WakeTrigger::Mention));
    for t in [
        WakeTrigger::Assignment,
        WakeTrigger::Comment,
        WakeTrigger::Automation,
        WakeTrigger::OnDemand,
    ] {
        assert!(r.wakes_on(t), "{t:?}");
    }
    let timer_on = WakeRules {
        timer_enabled: true,
        ..r
    };
    assert!(timer_on.wakes_on(WakeTrigger::Timer));
    assert!(
        !timer_on.wakes_on(WakeTrigger::Mention),
        "never, whatever the rules"
    );
}

#[test]
fn validation_names_the_bad_field() {
    let ok = WakeRules::default();
    let cases = [
        (
            WakeRules {
                timer_interval_minutes: 4,
                ..ok
            },
            "timer interval",
        ),
        (
            WakeRules {
                timer_interval_minutes: 1441,
                ..ok
            },
            "timer interval",
        ),
        (
            WakeRules {
                cooldown_seconds: 86_401,
                ..ok
            },
            "cooldown",
        ),
        (
            WakeRules {
                max_concurrent_runs: 0,
                ..ok
            },
            "concurrent",
        ),
        (
            WakeRules {
                max_concurrent_runs: 9,
                ..ok
            },
            "concurrent",
        ),
    ];
    for (rules, field) in cases {
        let err = rules.validate().unwrap_err();
        assert!(matches!(err, OrgError::Invalid(_)));
        assert!(err.to_string().contains(field), "{err}");
    }
    assert!(
        WakeRules {
            cooldown_seconds: 0,
            ..ok
        }
        .validate()
        .is_ok()
    );
}

#[test]
fn duplicate_wakes_merge_per_employee_and_task() {
    let (a, b) = (EmployeeId::new(), EmployeeId::new());
    let (t1, t2) = (TaskId::new(), TaskId::new());
    let batch = coalesce_wakes(
        [
            req(a, Some(t1), WakeTrigger::Comment, 5),
            req(a, Some(t1), WakeTrigger::Assignment, 1),
            req(b, Some(t1), WakeTrigger::Comment, 2),
            req(a, Some(t1), WakeTrigger::Comment, 9),
            req(a, Some(t2), WakeTrigger::Automation, 3),
            req(a, None, WakeTrigger::OnDemand, 4),
            req(a, None, WakeTrigger::OnDemand, 7),
        ],
        |_| WakeRules::default(),
    );
    assert!(batch.ignored.is_empty());
    let keys: Vec<_> = batch
        .wakes
        .iter()
        .map(|w| (w.employee_id, w.task_id))
        .collect();
    assert_eq!(
        keys,
        vec![(a, Some(t1)), (b, Some(t1)), (a, Some(t2)), (a, None)]
    );
    let first = &batch.wakes[0];
    assert_eq!(first.merged, 3);
    assert_eq!(
        first.triggers,
        vec![WakeTrigger::Assignment, WakeTrigger::Comment]
    );
    assert_eq!(first.first_requested_at, t0() + Duration::seconds(1));
    assert_eq!(first.last_requested_at, t0() + Duration::seconds(9));
    assert_eq!(batch.wakes[3].merged, 2);
    assert_eq!(batch.wakes[3].triggers, vec![WakeTrigger::OnDemand]);
}

#[test]
fn mentions_and_disabled_timers_wake_no_one_but_are_reported() {
    let (quiet, ticking) = (EmployeeId::new(), EmployeeId::new());
    let task = Some(TaskId::new());
    let rules = |e: EmployeeId| WakeRules {
        timer_enabled: e == ticking,
        ..WakeRules::default()
    };
    let batch = coalesce_wakes(
        [
            req(quiet, task, WakeTrigger::Mention, 0),
            req(quiet, None, WakeTrigger::Timer, 1),
            req(ticking, None, WakeTrigger::Timer, 2),
            req(ticking, task, WakeTrigger::Mention, 3),
        ],
        rules,
    );
    assert_eq!(batch.wakes.len(), 1);
    assert_eq!(batch.wakes[0].employee_id, ticking);
    assert_eq!(batch.wakes[0].triggers, vec![WakeTrigger::Timer]);
    let why: Vec<_> = batch
        .ignored
        .iter()
        .map(|(r, w)| (r.employee_id, *w))
        .collect();
    assert_eq!(
        why,
        vec![
            (quiet, NotWoken::MentionOnly),
            (quiet, NotWoken::TimerOff),
            (ticking, NotWoken::MentionOnly),
        ]
    );
    // A mention merged with a real trigger does not add itself to the wake.
    let mixed = coalesce_wakes(
        [
            req(quiet, task, WakeTrigger::Mention, 0),
            req(quiet, task, WakeTrigger::Comment, 1),
        ],
        |_| WakeRules::default(),
    );
    assert_eq!(mixed.wakes[0].triggers, vec![WakeTrigger::Comment]);
    assert_eq!(mixed.wakes[0].merged, 1);
}

#[test]
fn admission_enforces_concurrency_then_cooldown() {
    let rules = WakeRules {
        cooldown_seconds: 60,
        max_concurrent_runs: 2,
        ..WakeRules::default()
    };
    let now = t0();
    assert_eq!(admit(&rules, 0, None, now), Admission::Start);
    assert_eq!(
        admit(&rules, 2, None, now),
        Admission::AtCapacity { running: 2, max: 2 }
    );
    let ended = now - Duration::seconds(30);
    assert_eq!(
        admit(&rules, 1, Some(ended), now),
        Admission::Cooldown {
            until: now + Duration::seconds(30)
        }
    );
    assert_eq!(
        admit(&rules, 1, Some(now - Duration::seconds(60)), now),
        Admission::Start
    );
    let no_cooldown = WakeRules {
        cooldown_seconds: 0,
        ..rules
    };
    assert_eq!(admit(&no_cooldown, 0, Some(now), now), Admission::Start);
}

#[test]
fn quiet_levels_follow_the_thresholds() {
    let t = QuietThresholds::default();
    assert_eq!((t.amber_minutes, t.red_minutes), (5, 15));
    let now = t0();
    let ago = |m: i64, s: i64| now - Duration::minutes(m) - Duration::seconds(s);
    assert_eq!(t.classify(now, now), QuietLevel::Normal);
    assert_eq!(t.classify(ago(4, 59), now), QuietLevel::Normal);
    assert_eq!(t.classify(ago(5, 0), now), QuietLevel::Amber);
    assert_eq!(t.classify(ago(14, 59), now), QuietLevel::Amber);
    assert_eq!(t.classify(ago(15, 0), now), QuietLevel::Red);
    assert_eq!(t.classify(ago(600, 0), now), QuietLevel::Red);
    assert_eq!(
        t.classify(now + Duration::minutes(30), now),
        QuietLevel::Normal,
        "skew"
    );
    assert_eq!(
        aai_org::quiet::classify(&t, ago(6, 0), now),
        QuietLevel::Amber
    );

    for (amber, red) in [(0, 5), (5, 5), (10, 5), (5, 1441)] {
        let bad = QuietThresholds {
            amber_minutes: amber,
            red_minutes: red,
        };
        assert!(
            matches!(bad.validate(), Err(OrgError::Invalid(_))),
            "{amber}/{red}"
        );
    }
    assert!(
        QuietThresholds {
            amber_minutes: 1,
            red_minutes: 1440
        }
        .validate()
        .is_ok()
    );
}

#[tokio::test]
async fn wake_rules_are_stored_per_employee_by_a_person_only() {
    let h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let e = h.hire(c.id, "Ada", RoleKind::Ceo, None, None).await;
    let owner = human_owner().await;
    assert_eq!(h.org.wake_rules(e.id).await.unwrap(), WakeRules::default());

    let wanted = WakeRules {
        timer_enabled: true,
        timer_interval_minutes: 30,
        cooldown_seconds: 120,
        max_concurrent_runs: 3,
    };
    let refused = h
        .org
        .set_wake_rules(e.id, wanted, &Actor::Employee(e.id))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, OrgError::PermissionDenied(_)),
        "{refused}"
    );
    assert_eq!(h.org.wake_rules(e.id).await.unwrap(), WakeRules::default());

    let change = h.org.set_wake_rules(e.id, wanted, &owner).await.unwrap();
    assert_eq!(change.before, WakeRules::default());
    assert_eq!(change.after, wanted);
    assert_eq!(h.org.wake_rules(e.id).await.unwrap(), wanted);
    let again = h
        .org
        .set_wake_rules(e.id, WakeRules::default(), &owner)
        .await
        .unwrap();
    assert_eq!(again.before, wanted);

    let bad = WakeRules {
        max_concurrent_runs: 0,
        ..wanted
    };
    assert!(matches!(
        h.org.set_wake_rules(e.id, bad, &owner).await,
        Err(OrgError::Invalid(_))
    ));
    let ghost = EmployeeId::new();
    assert!(matches!(
        h.org.wake_rules(ghost).await,
        Err(OrgError::EmployeeNotFound(_))
    ));
    assert!(matches!(
        h.org.set_wake_rules(ghost, wanted, &owner).await,
        Err(OrgError::EmployeeNotFound(_))
    ));
}

#[tokio::test]
async fn quiet_thresholds_are_stored_per_company_by_a_person_only() {
    let h = Harness::new().await;
    let a = h.company("A", CompanyPolicy::default()).await;
    let b = h.company("B", CompanyPolicy::default()).await;
    let owner = human_owner().await;
    let wanted = QuietThresholds {
        amber_minutes: 10,
        red_minutes: 30,
    };

    let refused = h
        .org
        .set_quiet_thresholds(a.id, wanted, &Actor::System)
        .await
        .unwrap_err();
    assert!(
        matches!(refused, OrgError::PermissionDenied(_)),
        "{refused}"
    );

    let change = h
        .org
        .set_quiet_thresholds(a.id, wanted, &owner)
        .await
        .unwrap();
    assert_eq!(change.before, QuietThresholds::default());
    assert_eq!(h.org.quiet_thresholds(a.id).await.unwrap(), wanted);
    assert_eq!(
        h.org.quiet_thresholds(b.id).await.unwrap(),
        QuietThresholds::default()
    );

    let bad = QuietThresholds {
        amber_minutes: 30,
        red_minutes: 10,
    };
    assert!(matches!(
        h.org.set_quiet_thresholds(a.id, bad, &owner).await,
        Err(OrgError::Invalid(_))
    ));
    assert_eq!(h.org.quiet_thresholds(a.id).await.unwrap(), wanted);

    h.org.delete_company(a.id).await.unwrap();
    let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM company_quiet_thresholds")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert_eq!(rows, 0, "thresholds go with the company");
}
