//! Schedules written in plain words, through the application: read without a
//! model, previewed without changing anything, saved as the owner confirmed
//! them, and refused across companies or without a signed-in person.

use aai_app::AppCore;
use aai_app::automations::plain::{PhraseReading, ScheduledTaskDraft};
use aai_automation::{ScheduleSpec, Trigger, Weekday};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId};
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::Actor;
use chrono::{Datelike, Timelike};

struct World {
    core: AppCore,
    owner: Actor,
    company: CompanyId,
    ada: EmployeeId,
    _dir: tempfile::TempDir,
}

async fn hire(core: &AppCore, company: CompanyId, name: &str) -> EmployeeId {
    core.org
        .hire_employee(NewEmployee::new(
            company,
            name,
            "Writer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = hire(&core, company, "Ada").await;
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let (session, _) = authority.start_unlocked_session().await.unwrap();
    World {
        core,
        owner: session.actor(),
        company,
        ada,
        _dir: dir,
    }
}

impl World {
    /// The draft the screen builds from a sentence.
    fn draft(&self, sentence: &str) -> ScheduledTaskDraft {
        let PhraseReading::Understood(p) = self.core.schedule_phrase_read(sentence) else {
            panic!("not understood: {sentence}");
        };
        ScheduledTaskDraft {
            company_id: self.company,
            employee_id: Some(self.ada),
            task: p.task,
            spec: p.spec,
            timezone: "Europe/Warsaw".into(),
            check: None,
            model: None,
        }
    }

    async fn saved(&self) -> usize {
        self.core.automations_list(None).await.unwrap().len()
    }
}

#[tokio::test]
async fn a_sentence_becomes_the_schedule_that_was_previewed() {
    let w = world().await;
    let draft = w.draft("W każdy poniedziałek o 9 podsumuj otwarte PR-y");

    let p = w
        .core
        .scheduled_task_preview(&w.owner, &draft)
        .await
        .unwrap();
    assert_eq!(p.next_runs.len(), 3);
    let zone: aai_automation::Tz = "Europe/Warsaw".parse().unwrap();
    for at in &p.next_runs {
        let local = at.with_timezone(&zone);
        assert_eq!(
            (local.weekday(), local.hour(), local.minute()),
            (chrono::Weekday::Mon, 9, 0)
        );
    }
    assert!((4..=5).contains(&p.runs_per_month), "{}", p.runs_per_month);
    assert_eq!(p.tools, w.core.org.effective_tools(w.ada).await.unwrap());
    // No model is connected: no figure is made up.
    assert!(p.cost.model.is_none() && p.cost.no_model.is_some());
    assert_eq!((p.cost.cost, p.month), (None, None));
    assert_eq!(w.saved().await, 0, "a preview saves nothing");

    let wf = w
        .core
        .automation_create_scheduled_task(&w.owner, &draft, false)
        .await
        .unwrap();
    assert!(!wf.spec.enabled, "off unless the owner switches it on");
    assert_eq!(wf.spec.name, "Podsumuj otwarte PR-y");
    let Trigger::Schedule { schedule } = &wf.spec.trigger else {
        panic!("{:?}", wf.spec.trigger);
    };
    assert_eq!(
        schedule.spec,
        ScheduleSpec::Weekly {
            days: vec![Weekday::Mon],
            time: "09:00".into()
        }
    );
    assert_eq!(schedule.timezone, "Europe/Warsaw");

    let on = w
        .core
        .automation_create_scheduled_task(&w.owner, &draft, true)
        .await
        .unwrap();
    assert!(on.spec.enabled);
    let next = w.core.automations_list(None).await.unwrap();
    let next = next.iter().find(|v| v.workflow.id == on.id).unwrap();
    assert_eq!(next.next_run_at, Some(p.next_runs[0]));
}

#[tokio::test]
async fn a_run_gives_the_task_to_the_chosen_employee() {
    let w = world().await;
    let handle = w.core.start_automation().await.unwrap();
    let wf = w
        .core
        .automation_create_scheduled_task(
            &w.owner,
            &w.draft("every weekday at 9 check the build"),
            true,
        )
        .await
        .unwrap();
    let run = w.core.automation_run_now(&w.owner, wf.id).await.unwrap();
    let run = run.run.expect("started").id;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    while w
        .core
        .automation_run(run)
        .await
        .unwrap()
        .run
        .finished_at
        .is_none()
    {
        assert!(tokio::time::Instant::now() < deadline, "the run hangs");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let detail = w.core.automation_run(run).await.unwrap();
    let output = detail.steps[0].output.clone().unwrap_or_default();
    assert_eq!(output["assignee_id"], w.ada.to_string(), "{detail:?}");
    handle.shutdown().await.unwrap();
}

#[tokio::test]
async fn what_cannot_be_kept_is_refused_and_nothing_is_saved() {
    let w = world().await;
    assert!(matches!(
        w.core
            .schedule_phrase_read("every other Monday at 9 write it"),
        PhraseReading::Problem { .. }
    ));

    let other = w
        .core
        .org
        .create_company(NewCompany::named("Other"))
        .await
        .unwrap()
        .id;
    let stranger = hire(&w.core, other, "Eve").await;
    let good = w.draft("every day at 9 write a recap");
    let bad = [
        ScheduledTaskDraft {
            employee_id: Some(stranger),
            ..good.clone()
        },
        ScheduledTaskDraft {
            timezone: "Mars/Olympus".into(),
            ..good.clone()
        },
        ScheduledTaskDraft {
            task: "  ".into(),
            ..good.clone()
        },
        ScheduledTaskDraft {
            task: "write {{ trigger.payload }}".into(),
            ..good.clone()
        },
    ];
    for draft in &bad {
        let preview = w.core.scheduled_task_preview(&w.owner, draft).await;
        assert!(matches!(preview, Err(CoreError::Invalid(_))), "{preview:?}");
        let saved = w
            .core
            .automation_create_scheduled_task(&w.owner, draft, true)
            .await;
        assert!(matches!(saved, Err(CoreError::Invalid(_))), "{saved:?}");
    }

    // Not a person: neither the preview nor the automation.
    let system = Actor::System;
    assert!(w.core.scheduled_task_preview(&system, &good).await.is_err());
    assert!(
        w.core
            .automation_create_scheduled_task(&system, &good, true)
            .await
            .is_err()
    );
    // Refused for who is asking, before anything is said about the draft.
    let probe = w
        .core
        .automation_create_scheduled_task(&system, &bad[0], true)
        .await;
    assert!(!matches!(probe, Err(CoreError::Invalid(_))), "{probe:?}");
    assert_eq!(w.saved().await, 0);
}
