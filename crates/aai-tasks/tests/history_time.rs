//! Status history, actors, time tracking, single-task progress and pauses.

mod common;

use aai_core::EventKind;
use aai_core::id::{EmployeeId, TaskId};
use aai_tasks::{
    Actor, FailureCategory, FailureInfo, NewProject, NewTask, Origin, PauseScope, ProjectStatus,
    TaskError, TaskProgressBasis, TaskResult, TaskStatus, Transition,
};
use chrono::Duration;
use common::{Fx, evidence, passing};

// ---------------------------------------------------------------- history

#[tokio::test]
async fn every_status_change_is_recorded_with_its_actor_and_cause() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("t").await;
    let owner = fx.svc.acting_as(Actor::Owner);
    owner
        .transition(t.id, Transition::to(TaskStatus::Ready))
        .await
        .unwrap();
    fx.svc.assign(t.id, who).await.unwrap();
    let worker = fx.svc.acting_as(Actor::Employee(who));
    worker
        .transition(t.id, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap();
    worker.complete(t.id, passing(0)).await.unwrap();

    let history = fx.svc.status_history(t.id).await.unwrap();
    let seen: Vec<(Option<TaskStatus>, TaskStatus, Actor, &str)> = history
        .iter()
        .map(|h| (h.from, h.to, h.actor, h.cause.as_str()))
        .collect();
    use TaskStatus::*;
    assert_eq!(
        seen,
        vec![
            (None, Backlog, Actor::System, "created"),
            (Some(Backlog), Ready, Actor::Owner, "transition"),
            (Some(Ready), Assigned, Actor::System, "assigned"),
            (
                Some(Assigned),
                InProgress,
                Actor::Employee(who),
                "transition"
            ),
            (
                Some(InProgress),
                Completed,
                Actor::Employee(who),
                "transition"
            ),
        ]
    );
    assert!(
        history
            .windows(2)
            .all(|w| w[0].seq < w[1].seq && w[0].at <= w[1].at)
    );

    // The same actor travels in every event payload.
    let events = fx.drain_kind(EventKind::TaskStatusChanged);
    assert_eq!(events.len(), 4);
    assert_eq!(
        events[0].payload["actor"],
        serde_json::json!({"kind": "owner"})
    );
    assert_eq!(
        events[1].payload["actor"],
        serde_json::json!({"kind": "system"})
    );
    assert_eq!(
        events[3].payload["actor"],
        serde_json::json!({"kind": "employee", "id": who})
    );
    // The handle the fixture holds is untouched by `acting_as`.
    assert_eq!(fx.svc.actor(), Actor::System);
    assert!(matches!(
        fx.svc.status_history(TaskId::new()).await.unwrap_err(),
        TaskError::NotFound { .. }
    ));
}

#[tokio::test]
async fn cascaded_side_effects_are_recorded_too() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dep = fx.task("dep").await;
    let waiting = fx.task_depending_on("waiting", &[dep.id]).await;
    let also = fx.task_depending_on("also waiting", &[dep.id]).await;

    // Completion promotes both dependents; the promotion is attributed to
    // the completing actor and labelled as a dependency change.
    fx.start(dep.id, who).await;
    fx.svc
        .acting_as(Actor::Employee(who))
        .complete(dep.id, passing(0))
        .await
        .unwrap();
    for id in [waiting.id, also.id] {
        let last = fx.svc.status_history(id).await.unwrap().pop().unwrap();
        assert_eq!(
            (last.from, last.to, last.cause.as_str(), last.actor),
            (
                Some(TaskStatus::Backlog),
                TaskStatus::Ready,
                "dependency_change",
                Actor::Employee(who)
            )
        );
    }

    // Failing blocks dependents; the failure category is recorded on the entry.
    let flaky = fx.task("flaky").await;
    let victim = fx.task_depending_on("victim", &[flaky.id]).await;
    fx.start(flaky.id, who).await;
    fx.svc
        .fail(
            flaky.id,
            FailureInfo {
                category: FailureCategory::Tool,
                message: "compiler crashed".into(),
            },
        )
        .await
        .unwrap();
    let failed = fx
        .svc
        .status_history(flaky.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(failed.failure_category, Some(FailureCategory::Tool));
    assert_eq!(failed.reason.as_deref(), Some("compiler crashed"));
    let blocked = fx
        .svc
        .status_history(victim.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (blocked.to, blocked.cause.as_str()),
        (TaskStatus::Blocked, "dependency_change")
    );
    assert!(blocked.reason.unwrap().contains("\"flaky\" (failed)"));

    // Cancelling a parent cancels its subtree, one entry per descendant.
    let parent = fx.task("parent").await;
    let child = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("child")
        })
        .await
        .unwrap();
    fx.svc
        .acting_as(Actor::Owner)
        .cancel(parent.id, "scope cut")
        .await
        .unwrap();
    let cancelled = fx
        .svc
        .status_history(child.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (cancelled.to, cancelled.cause.as_str(), cancelled.actor),
        (TaskStatus::Cancelled, "parent_cancelled", Actor::Owner)
    );

    // A stale status healed by the refresh leaves a trace as well.
    let a = fx.task("a").await;
    let b = fx.task_depending_on("b", &[a.id]).await;
    fx.force_status(b.id, TaskStatus::Ready).await;
    let before = fx.svc.status_history(b.id).await.unwrap().len();
    fx.svc.refresh_readiness(fx.company).await.unwrap();
    let after = fx.svc.status_history(b.id).await.unwrap();
    assert_eq!(after.len(), before + 1);
    assert_eq!(after.last().unwrap().cause, "readiness_refresh");
}

// ------------------------------------------------------------------- time

#[tokio::test]
async fn time_is_accounted_from_status_intervals_across_pause_and_resume() {
    let fx = Fx::with_manual_clock().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("t").await;
    let created = fx.time();

    fx.advance(Duration::hours(2)); // 2h in backlog: not work
    let started = fx.start(t.id, who).await;
    let first_start = fx.time();
    assert_eq!(started.started_at, Some(first_start));

    fx.advance(Duration::minutes(30)); // 30m of work
    let running = fx.svc.actual_time(t.id).await.unwrap();
    assert!(running.running);
    assert_eq!(running.seconds, 1800.0);

    let paused = fx
        .svc
        .pause_tasks(PauseScope::Task(t.id), Actor::Owner, "lunch")
        .await
        .unwrap();
    assert_eq!(paused.active().len(), 1);
    fx.advance(Duration::hours(5)); // paused: the clock does not run
    let held = fx.svc.actual_time(t.id).await.unwrap();
    assert_eq!((held.seconds, held.running), (1800.0, false));

    fx.svc
        .resume_tasks(PauseScope::Task(t.id), Actor::Owner)
        .await
        .unwrap();
    fx.advance(Duration::minutes(15)); // 15m more work
    fx.go(t.id, TaskStatus::Testing).await;
    fx.advance(Duration::minutes(15)); // testing is work too
    fx.go(t.id, TaskStatus::Waiting).await;
    fx.advance(Duration::hours(1)); // waiting is not
    fx.go(t.id, TaskStatus::InProgress).await;
    fx.advance(Duration::minutes(60));
    let done = fx.svc.complete(t.id, passing(0)).await.unwrap().task;

    // 30 + 15 + 15 + 60 minutes of work.
    assert_eq!(done.active_micros, 120 * 60 * 1_000_000);
    assert_eq!(
        done.started_at,
        Some(first_start),
        "started_at is the FIRST start"
    );
    assert_eq!(done.completed_at, Some(fx.time()));
    fx.advance(Duration::days(3)); // nothing accrues after completion
    let actual = fx.svc.actual_time(t.id).await.unwrap();
    assert_eq!((actual.seconds, actual.running), (7200.0, false));
    assert_eq!(actual.started_at, Some(first_start));

    // The per-status breakdown, computed independently from the history
    // rows, agrees with the accumulator.
    let by_status = fx.svc.time_in_status(t.id).await.unwrap();
    assert!(by_status.complete);
    assert_eq!(by_status.active_seconds, 7200.0);
    assert_eq!(
        by_status.seconds_by_status[&TaskStatus::InProgress],
        105.0 * 60.0
    );
    assert_eq!(
        by_status.seconds_by_status[&TaskStatus::Testing],
        15.0 * 60.0
    );
    assert_eq!(
        by_status.seconds_by_status[&TaskStatus::Paused],
        5.0 * 3600.0
    );
    assert_eq!(by_status.seconds_by_status[&TaskStatus::Waiting], 3600.0);
    assert_eq!(by_status.current, Some(TaskStatus::Completed));
    let total: f64 = by_status.seconds_by_status.values().sum();
    assert_eq!(
        total,
        (done.completed_at.unwrap() - created).num_seconds() as f64
    );
}

#[tokio::test]
async fn time_before_tracking_existed_is_not_invented() {
    let fx = Fx::with_manual_clock().await;
    let who = fx.add_employee("Ada").await;
    let t = fx.task("legacy").await;
    fx.start(t.id, who).await;
    // Simulate a row that was already in progress when the columns were added.
    sqlx::query("UPDATE tasks SET status_changed_at = NULL, started_at = NULL WHERE id = ?")
        .bind(t.id.to_string())
        .execute(fx.db.pool())
        .await
        .unwrap();
    fx.advance(Duration::hours(4));
    let unknown = fx.svc.actual_time(t.id).await.unwrap();
    assert_eq!(
        (unknown.seconds, unknown.running, unknown.started_at),
        (0.0, false, None)
    );
    let moved = fx.go(t.id, TaskStatus::Reviewing).await;
    assert_eq!(
        moved.active_micros, 0,
        "an interval of unknown length adds nothing"
    );
    assert_eq!(moved.started_at, Some(fx.time()));
    fx.advance(Duration::minutes(10));
    assert_eq!(fx.svc.actual_time(t.id).await.unwrap().seconds, 600.0);
}

#[tokio::test]
async fn task_progress_is_derived_and_the_note_is_only_a_note() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;

    // No subtasks, no criteria: nothing measurable until it is done.
    let plain = fx.task("plain").await;
    fx.start(plain.id, who).await;
    let p = fx.svc.task_progress(plain.id).await.unwrap();
    assert_eq!((p.percent, p.basis), (Some(0.0), TaskProgressBasis::Status));
    fx.drain();

    // An agent may say what it likes; the number does not move.
    let noted = fx
        .svc
        .acting_as(Actor::Employee(who))
        .set_progress_note(plain.id, Some("  90% done, trust me ".into()))
        .await
        .unwrap();
    let note = noted.progress_note.clone().unwrap();
    assert_eq!(note.text, "90% done, trust me");
    assert!(note.self_reported);
    assert_eq!(note.by, Actor::Employee(who));
    assert_eq!(fx.svc.get_task(plain.id).await.unwrap(), noted);
    let events = fx.drain_kind(EventKind::TaskUpdated);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].payload["change"], "progress_note");
    assert_eq!(events[0].payload["self_reported"], true);
    let p = fx.svc.task_progress(plain.id).await.unwrap();
    assert_eq!(p.percent, Some(0.0));
    assert_eq!(p.self_reported_note.unwrap().text, "90% done, trust me");
    let cleared = fx.svc.set_progress_note(plain.id, None).await.unwrap();
    assert_eq!(cleared.progress_note, None);
    fx.svc.complete(plain.id, passing(0)).await.unwrap();
    assert_eq!(
        fx.svc.task_progress(plain.id).await.unwrap().percent,
        Some(100.0)
    );

    // Criteria: verified share, never 100 before completion.
    let c = fx
        .task_with_criteria("criteria", &["a", "b", "c", "d"])
        .await;
    fx.start(c.id, who).await;
    fx.svc
        .record_result(
            c.id,
            TaskResult {
                evidence: vec![evidence(Some(0), true), evidence(Some(1), false)],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let p = fx.svc.task_progress(c.id).await.unwrap();
    assert_eq!(
        (p.percent, p.basis, p.done, p.total),
        (Some(25.0), TaskProgressBasis::Criteria, 1, 4)
    );
    fx.svc.record_result(c.id, passing(4)).await.unwrap();
    assert_eq!(
        fx.svc.task_progress(c.id).await.unwrap().percent,
        Some(99.0)
    );

    // Subtasks: mean of the live children, cancelled ones ignored.
    let parent = fx.task("parent").await;
    let mut kids = Vec::new();
    for title in ["k1", "k2", "k3"] {
        let k = fx
            .svc
            .create_task(NewTask {
                parent: Some(parent.id),
                ..fx.new_task(title)
            })
            .await
            .unwrap();
        kids.push(k.id);
    }
    fx.finish(kids[0], who).await;
    fx.svc.cancel(kids[2], "dropped").await.unwrap();
    let p = fx.svc.task_progress(parent.id).await.unwrap();
    assert_eq!(
        (p.percent, p.basis, p.done, p.total),
        (Some(50.0), TaskProgressBasis::Subtasks, 1, 2)
    );
    assert_eq!(fx.svc.task_progress(kids[2]).await.unwrap().percent, None);
    assert_eq!(fx.svc.task_detail(parent.id).await.unwrap().progress, p);
}

// ------------------------------------------------------------------ pause

#[tokio::test]
async fn pausing_a_project_holds_everything_in_motion_and_resume_restores_it() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let other = fx.add_employee("Bob").await;
    let project = fx
        .svc
        .create_project(NewProject {
            status: Some(ProjectStatus::Active),
            ..NewProject::new(fx.company, "P")
        })
        .await
        .unwrap();
    let mk = |title: &str| NewTask {
        project: Some(project.id),
        ..fx.new_task(title)
    };
    let backlog = fx.svc.create_task(mk("backlog")).await.unwrap();
    let working = fx.svc.create_task(mk("working")).await.unwrap();
    let reviewing = fx.svc.create_task(mk("reviewing")).await.unwrap();
    let waiting = fx.svc.create_task(mk("waiting")).await.unwrap();
    let done = fx.svc.create_task(mk("done")).await.unwrap();
    let failed = fx.svc.create_task(mk("failed")).await.unwrap();
    let outside = fx.task("outside the project").await;
    fx.start(working.id, who).await;
    fx.svc
        .set_phase(working.id, Some("Researching".into()))
        .await
        .unwrap();
    fx.start(reviewing.id, other).await;
    fx.go(reviewing.id, TaskStatus::Reviewing).await;
    fx.svc
        .transition(
            waiting.id,
            Transition::to(TaskStatus::Waiting).with_reason("customer reply"),
        )
        .await
        .unwrap();
    fx.finish(done.id, who).await;
    fx.start(failed.id, who).await;
    fx.svc
        .transition(
            failed.id,
            Transition::to(TaskStatus::Failed).with_reason("boom"),
        )
        .await
        .unwrap();
    fx.drain();

    let outcome = fx
        .svc
        .pause_tasks(
            PauseScope::Project(project.id),
            Actor::Owner,
            "budget review",
        )
        .await
        .unwrap();
    let paused: Vec<TaskId> = outcome.paused.iter().map(|p| p.task).collect();
    assert_eq!(
        paused,
        vec![backlog.id, working.id, reviewing.id, waiting.id]
    );
    assert_eq!(outcome.not_held, vec![failed.id]);
    // Exactly the two that were being worked on need their runs paused.
    let active: Vec<(TaskId, Option<EmployeeId>)> = outcome
        .active()
        .iter()
        .map(|p| (p.task, p.assignee))
        .collect();
    assert_eq!(
        active,
        vec![(working.id, Some(who)), (reviewing.id, Some(other))]
    );
    assert_eq!(fx.status(done.id).await, TaskStatus::Completed);
    assert_eq!(fx.status(failed.id).await, TaskStatus::Failed);
    assert_eq!(fx.status(outside.id).await, TaskStatus::Backlog);
    assert_eq!(fx.drain_kind(EventKind::TaskStatusChanged).len(), 4);

    let held = fx.svc.get_task(working.id).await.unwrap();
    assert_eq!(held.status, TaskStatus::Paused);
    let info = held.pause.clone().unwrap();
    assert_eq!(
        (info.from, info.scope, info.by, info.reason.as_deref()),
        (
            TaskStatus::InProgress,
            PauseScope::Project(project.id),
            Actor::Owner,
            Some("budget review")
        )
    );
    assert_eq!(held.status_reason.clone().unwrap().message, "budget review");
    assert_eq!(held.effective_status(), TaskStatus::InProgress);

    // Paused work does not occupy capacity and is counted as paused.
    let load = fx.svc.employee_workload(fx.company).await.unwrap();
    let ada = load.iter().find(|w| w.employee == who).unwrap();
    assert_eq!((ada.active, ada.paused), (0, 1));
    assert_eq!(
        fx.svc
            .company_task_stats(fx.company)
            .await
            .unwrap()
            .counts
            .paused,
        4
    );

    // A paused task cannot be moved by a plain transition, only cancelled.
    let err = fx
        .svc
        .transition(working.id, Transition::to(TaskStatus::InProgress))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TaskError::Conflict(m) if m.contains("is paused by the owner")),
        "{err}"
    );
    // Pausing again changes nothing.
    let again = fx
        .svc
        .pause_tasks(PauseScope::Project(project.id), Actor::Owner, "again")
        .await
        .unwrap();
    assert!(again.paused.is_empty());
    assert_eq!(again.already_paused.len(), 4);
    assert_eq!(
        fx.svc
            .get_task(working.id)
            .await
            .unwrap()
            .pause
            .unwrap()
            .reason
            .as_deref(),
        Some("budget review"),
        "the earlier hold is kept as it was"
    );

    let resumed = fx
        .svc
        .resume_tasks(PauseScope::Project(project.id), Actor::Owner)
        .await
        .unwrap();
    assert!(resumed.still_held.is_empty());
    let back: Vec<(TaskId, TaskStatus, bool)> = resumed
        .resumed
        .iter()
        .map(|r| (r.task, r.to, r.resumes_work))
        .collect();
    assert_eq!(
        back,
        vec![
            (backlog.id, TaskStatus::Backlog, false),
            (working.id, TaskStatus::InProgress, true),
            (reviewing.id, TaskStatus::Reviewing, true),
            (waiting.id, TaskStatus::Waiting, false),
        ]
    );
    let restored = fx.svc.get_task(working.id).await.unwrap();
    assert_eq!(restored.pause, None);
    assert_eq!(restored.phase.as_deref(), Some("researching"));
    // The manual wait is a manual wait again, with its own reason.
    let w = fx.svc.get_task(waiting.id).await.unwrap();
    assert_eq!(w.status_reason.unwrap().message, "customer reply");
    let last = fx
        .svc
        .status_history(working.id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(
        (last.from, last.to, last.cause.as_str(), last.actor),
        (
            Some(TaskStatus::Paused),
            TaskStatus::InProgress,
            "resumed",
            Actor::Owner
        )
    );
}

#[tokio::test]
async fn a_pause_is_never_lifted_automatically_and_scopes_nest() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let dept = fx.add_department("Eng").await;
    let dep = fx.task("dep").await;
    let held = fx
        .svc
        .create_task(NewTask {
            dependencies: vec![dep.id],
            // An employee may only pause a task they manage.
            responsible_manager: Some(who),
            ..fx.new_task("held")
        })
        .await
        .unwrap();
    let in_dept = fx
        .svc
        .create_task(NewTask {
            department: Some(dept),
            ..fx.new_task("in dept")
        })
        .await
        .unwrap();

    // An individual hold, placed for its own reason.
    fx.svc
        .pause_tasks(
            PauseScope::Task(held.id),
            Actor::Employee(who),
            "needs a decision",
        )
        .await
        .unwrap();
    // Completing the dependency would normally promote it. Not while paused.
    fx.finish(dep.id, who).await;
    assert_eq!(fx.status(held.id).await, TaskStatus::Paused);
    assert!(
        fx.svc
            .refresh_readiness(fx.company)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(fx.status(held.id).await, TaskStatus::Paused);

    // Company-wide pause and resume: the narrower hold survives.
    let all = fx
        .svc
        .pause_tasks(PauseScope::Company(fx.company), Actor::Owner, "emergency")
        .await
        .unwrap();
    assert_eq!(all.already_paused, vec![held.id]);
    assert_eq!(all.paused.len(), 1);
    // A department resume lifts the company hold for its own tasks.
    let dept_resume = fx
        .svc
        .resume_tasks(PauseScope::Department(dept), Actor::Owner)
        .await
        .unwrap();
    assert_eq!(dept_resume.resumed.len(), 1);
    assert_eq!(fx.status(in_dept.id).await, TaskStatus::Backlog);
    let company_resume = fx
        .svc
        .resume_tasks(PauseScope::Company(fx.company), Actor::Owner)
        .await
        .unwrap();
    assert!(company_resume.resumed.is_empty());
    assert_eq!(company_resume.still_held, vec![held.id]);

    // Resuming the task itself lifts it, and the readiness rule catches up:
    // its dependency completed while it was held, so it lands on Ready.
    let own = fx
        .svc
        .resume_tasks(PauseScope::Task(held.id), Actor::Owner)
        .await
        .unwrap();
    assert_eq!(own.resumed[0].to, TaskStatus::Ready);
    assert_eq!(fx.status(held.id).await, TaskStatus::Ready);

    // A plain transition to Paused is a single-task hold; a paused task can
    // still be cancelled, which clears the hold.
    let p = fx
        .svc
        .transition(
            held.id,
            Transition::to(TaskStatus::Paused).with_reason("hold"),
        )
        .await
        .unwrap()
        .task;
    assert_eq!(p.pause.unwrap().scope, PauseScope::Task(held.id));
    let cancelled = fx.svc.cancel(held.id, "not needed").await.unwrap().task;
    assert_eq!(
        (cancelled.status, cancelled.pause),
        (TaskStatus::Cancelled, None)
    );

    // Pausing a task holds its open subtree; a lost owner means Ready on resume.
    let parent = fx.task("parent").await;
    let child = fx
        .svc
        .create_task(NewTask {
            parent: Some(parent.id),
            ..fx.new_task("child")
        })
        .await
        .unwrap();
    fx.start(child.id, who).await;
    let tree = fx
        .svc
        .pause_tasks(PauseScope::Task(parent.id), Actor::Owner, "")
        .await
        .unwrap();
    assert_eq!(tree.paused.len(), 2);
    fx.svc.unassign(child.id).await.unwrap();
    assert_eq!(fx.status(child.id).await, TaskStatus::Paused);
    fx.svc
        .resume_tasks(PauseScope::Task(parent.id), Actor::Owner)
        .await
        .unwrap();
    assert_eq!(fx.status(child.id).await, TaskStatus::Ready);
    // Unknown scopes are errors, not silent no-ops.
    assert!(matches!(
        fx.svc
            .pause_tasks(PauseScope::Task(TaskId::new()), Actor::Owner, "x")
            .await
            .unwrap_err(),
        TaskError::NotFound { .. }
    ));
    // Failed and finished work cannot be paused at all.
    let err = fx
        .svc
        .transition(dep.id, Transition::to(TaskStatus::Paused))
        .await
        .unwrap_err();
    assert!(matches!(err, TaskError::InvalidTransition { .. }));
}

#[tokio::test]
async fn paused_work_keeps_its_guard_against_unfinished_dependencies() {
    let fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let started = fx.task("started").await;
    fx.start(started.id, who).await;
    let unfinished = fx.task("unfinished").await;
    fx.svc
        .pause_tasks(PauseScope::Task(started.id), Actor::Owner, "hold")
        .await
        .unwrap();
    // Paused from InProgress still counts as started work.
    let err = fx
        .svc
        .add_dependency(started.id, unfinished.id)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, TaskError::Conflict(m) if m.contains("already in_progress")),
        "{err}"
    );
    // The scheduler never proposes paused work: it only ever sees Ready tasks.
    let ready = fx.task("ready").await;
    fx.go(ready.id, TaskStatus::Ready).await;
    fx.svc
        .pause_tasks(PauseScope::Task(ready.id), Actor::Owner, "hold")
        .await
        .unwrap();
    let listed = fx
        .svc
        .list_tasks(&aai_tasks::TaskFilter::company(fx.company).with_status(TaskStatus::Ready))
        .await
        .unwrap();
    assert!(listed.is_empty());
}

#[tokio::test]
async fn system_actions_carry_their_origin_into_history_and_events() {
    let mut fx = Fx::new().await;
    let who = fx.add_employee("Ada").await;
    let automation = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
    let auto = fx
        .svc
        .acting_with_origin(Actor::System, Origin::automation(automation));
    assert_eq!(auto.actor(), Actor::System);
    assert_eq!(
        auto.origin().map(Origin::as_str),
        Some(format!("automation:{automation}").as_str())
    );

    let t = auto
        .create_task(fx.new_task("nightly report"))
        .await
        .unwrap();
    auto.update_task(
        t.id,
        aai_tasks::TaskPatch {
            title: Some("nightly report v2".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    auto.transition(t.id, Transition::to(TaskStatus::Ready))
        .await
        .unwrap();
    // A claim made through the automation's handle is the worker's, set in
    // motion by the automation.
    auto.claim(t.id, who).await.unwrap();
    // A plain handle records no origin.
    fx.svc
        .acting_as(Actor::Owner)
        .transition(t.id, Transition::to(TaskStatus::Paused))
        .await
        .unwrap();

    let origin = format!("automation:{automation}");
    let history = fx.svc.status_history_with_origin(t.id).await.unwrap();
    let seen: Vec<(TaskStatus, Actor, Option<&str>)> = history
        .iter()
        .map(|h| {
            (
                h.entry.to,
                h.entry.actor,
                h.origin.as_ref().map(Origin::as_str),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (TaskStatus::Backlog, Actor::System, Some(origin.as_str())),
            (TaskStatus::Ready, Actor::System, Some(origin.as_str())),
            (
                TaskStatus::InProgress,
                Actor::Employee(who),
                Some(origin.as_str())
            ),
            (TaskStatus::Paused, Actor::Owner, None),
        ]
    );
    // The plain history is unchanged in shape.
    assert_eq!(fx.svc.status_history(t.id).await.unwrap().len(), 4);
    // The timeline says where it came from.
    let timeline = fx.svc.task_timeline(t.id, 50).await.unwrap();
    let created = timeline.iter().find(|e| e.kind == "task_created").unwrap();
    assert_eq!(created.payload["origin"], origin.as_str());
    assert!(created.summary.contains(&origin), "{}", created.summary);

    // Event payloads carry it, so loop guards can recognise their own work.
    let events = fx.drain();
    let of = |kind: EventKind| {
        events
            .iter()
            .filter(|e| e.kind == kind)
            .map(|e| e.payload.get("origin").cloned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        of(EventKind::TaskCreated),
        vec![Some(serde_json::json!(origin))]
    );
    assert_eq!(
        of(EventKind::TaskUpdated),
        vec![Some(serde_json::json!(origin))]
    );
    let changes = of(EventKind::TaskStatusChanged);
    assert_eq!(changes.first(), Some(&Some(serde_json::json!(origin))));
    assert_eq!(changes.last(), Some(&None), "no origin, no key");
}

#[test]
fn origins_are_validated_and_round_trip() {
    assert_eq!(Origin::worker().as_str(), "worker");
    assert_eq!(Origin::planner().as_str(), "planner");
    let run = Origin::new("run:abc-123").unwrap();
    assert_eq!(run.kind(), "run");
    assert_eq!(run.id(), Some("abc-123"));
    assert_eq!(Origin::worker().id(), None);
    for bad in ["", ":x", "has space", "line\nbreak", &"x".repeat(200)] {
        assert!(Origin::new(bad).is_err(), "{bad:?}");
    }
    let json = serde_json::to_value(&run).unwrap();
    assert_eq!(json, "run:abc-123");
    assert_eq!(serde_json::from_value::<Origin>(json).unwrap(), run);
    assert!(serde_json::from_value::<Origin>(serde_json::json!("bad origin")).is_err());
}
