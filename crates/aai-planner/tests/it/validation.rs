//! Every deterministic validation rule, one at a time, without any model.

use crate::common::{OBJECTIVE, resolved_plan, team};
use aai_core::id::EmployeeId;
use aai_planner::{
    CompanySnapshot, Estimate, EstimateUnit, IssueCode, Milestone, OpenQuestion, Plan, PlanLimits,
    PlanTask, StaffingGap, SuggestedOwner, ValidationReport, resolve_plan, validate_plan,
};

fn base() -> (crate::common::Team, CompanySnapshot, Plan) {
    let (team, snapshot) = team();
    let plan = resolved_plan(&team, &snapshot);
    (team, snapshot, plan)
}

fn check(plan: &Plan, snapshot: &CompanySnapshot) -> ValidationReport {
    validate_plan(plan, snapshot, &PlanLimits::default())
}

fn task<'a>(plan: &'a mut Plan, key: &str) -> &'a mut PlanTask {
    plan.tasks.iter_mut().find(|t| t.key == key).unwrap()
}

fn error(report: &ValidationReport, code: IssueCode) -> &aai_planner::ValidationIssue {
    report
        .errors
        .iter()
        .find(|e| e.code == code)
        .unwrap_or_else(|| panic!("expected {code:?}, got {:#?}", report.errors))
}

#[test]
fn the_reference_plan_is_valid_and_owners_are_resolved() {
    let (team, snapshot, plan) = base();
    let report = check(&plan, &snapshot);
    assert!(report.is_valid(), "{:#?}", report.errors);
    // Named by the model, resolved by role+skill (the retired expert is skipped), resolved by skill.
    assert_eq!(plan.task("editor").unwrap().owner_id(), Some(team.bob));
    assert_eq!(plan.task("sync").unwrap().owner_id(), Some(team.bob));
    assert_eq!(plan.task("e2e").unwrap().owner_id(), Some(team.cy));
    assert_eq!(plan.objective, OBJECTIVE);
    assert_eq!(plan.version, aai_planner::PLAN_VERSION);
}

#[test]
fn duplicate_and_malformed_keys_are_rejected() {
    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").key = "editor".into();
    let report = check(&plan, &snapshot);
    assert_eq!(
        error(&report, IssueCode::DuplicateKey).subject,
        "task 'editor'"
    );

    let (_, snapshot, mut plan) = base();
    task(&mut plan, "e2e").key = "end to end!".into();
    assert!(check(&plan, &snapshot).has_error(IssueCode::InvalidKey));

    let (_, snapshot, mut plan) = base();
    task(&mut plan, "e2e").key = uuid::Uuid::now_v7().to_string();
    assert!(
        error(&check(&plan, &snapshot), IssueCode::InvalidKey)
            .message
            .contains("UUID")
    );

    let (_, snapshot, mut plan) = base();
    plan.milestones[1].key = "local".into();
    assert_eq!(
        error(&check(&plan, &snapshot), IssueCode::DuplicateKey).subject,
        "milestone 'local'"
    );
}

#[test]
fn dangling_and_self_dependencies_are_rejected() {
    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").depends_on = vec!["editor".into(), "ghost".into()];
    let report = check(&plan, &snapshot);
    let e = error(&report, IssueCode::DanglingDependency);
    assert_eq!(e.subject, "task 'sync'");
    assert!(e.message.contains("'ghost'"));

    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").depends_on = vec!["sync".into()];
    assert!(check(&plan, &snapshot).has_error(IssueCode::SelfDependency));
}

#[test]
fn a_dependency_cycle_is_reported_with_its_path() {
    let (_, snapshot, mut plan) = base();
    // editor -> e2e -> sync -> editor
    task(&mut plan, "editor").depends_on = vec!["e2e".into()];
    task(&mut plan, "editor").milestone = "sync".into();
    let report = check(&plan, &snapshot);
    let e = error(&report, IssueCode::DependencyCycle);
    assert_eq!(e.related, vec!["editor", "e2e", "sync", "editor"]);
    assert!(e.message.contains("editor -> e2e -> sync -> editor"));
    // Depth is not computed for a cyclic graph.
    assert!(!report.has_error(IssueCode::TooDeep));
}

#[test]
fn acceptance_criteria_must_exist_and_be_checkable() {
    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").acceptance_criteria.clear();
    assert_eq!(
        error(&check(&plan, &snapshot), IssueCode::NoAcceptanceCriteria).subject,
        "task 'sync'"
    );

    for vague in [
        "",
        "Works correctly",
        "The feature is done.",
        "It should work as expected",
        "Build passes",
    ] {
        let (_, snapshot, mut plan) = base();
        task(&mut plan, "sync")
            .acceptance_criteria
            .push(vague.into());
        let report = check(&plan, &snapshot);
        let e = error(&report, IssueCode::VagueCriterion);
        assert!(
            e.message.contains("criterion #2"),
            "{vague:?}: {}",
            e.message
        );
    }
}

#[test]
fn every_task_belongs_to_an_existing_milestone() {
    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").milestone = String::new();
    assert!(check(&plan, &snapshot).has_error(IssueCode::MissingMilestone));

    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").milestone = "beta".into();
    assert!(
        error(&check(&plan, &snapshot), IssueCode::UnknownMilestone)
            .message
            .contains("'beta'")
    );
}

#[test]
fn milestones_need_checkable_exit_criteria_and_respect_their_order() {
    let (_, snapshot, mut plan) = base();
    plan.milestones[0].exit_criteria.clear();
    assert!(check(&plan, &snapshot).has_error(IssueCode::MilestoneExitCriteria));

    let (_, snapshot, mut plan) = base();
    plan.milestones[0].exit_criteria = vec!["Everything works".into()];
    assert!(check(&plan, &snapshot).has_error(IssueCode::MilestoneExitCriteria));

    // A task of the first milestone waiting for one of the second.
    let (_, snapshot, mut plan) = base();
    task(&mut plan, "editor").depends_on = vec![];
    task(&mut plan, "sync").depends_on = vec![];
    task(&mut plan, "editor").depends_on = vec!["sync".into()];
    let report = check(&plan, &snapshot);
    assert_eq!(
        error(&report, IssueCode::MilestoneOrder).related,
        vec!["editor", "sync"]
    );

    let (_, snapshot, mut plan) = base();
    plan.milestones.push(Milestone {
        key: "later".into(),
        title: "Later".into(),
        description: String::new(),
        exit_criteria: vec!["The release notes are published on the website".into()],
    });
    let report = check(&plan, &snapshot);
    assert!(report.is_valid());
    assert!(report.has_warning(IssueCode::EmptyMilestone));
}

#[test]
fn size_is_bounded_by_configurable_limits() {
    let (_, snapshot, plan) = base();
    let report = validate_plan(
        &plan,
        &snapshot,
        &PlanLimits {
            max_tasks: 2,
            ..PlanLimits::default()
        },
    );
    assert!(
        error(&report, IssueCode::TooManyTasks)
            .message
            .contains("3 tasks (limit 2)")
    );

    let report = validate_plan(
        &plan,
        &snapshot,
        &PlanLimits {
            max_milestones: 1,
            ..PlanLimits::default()
        },
    );
    assert!(report.has_error(IssueCode::TooManyMilestones));

    // editor -> sync -> e2e is a chain of three.
    let report = validate_plan(
        &plan,
        &snapshot,
        &PlanLimits {
            max_depth: 2,
            ..PlanLimits::default()
        },
    );
    let e = error(&report, IssueCode::TooDeep);
    assert_eq!(e.related, vec!["editor", "sync", "e2e"]);
    assert!(
        validate_plan(
            &plan,
            &snapshot,
            &PlanLimits {
                max_depth: 3,
                ..PlanLimits::default()
            }
        )
        .is_valid()
    );
}

#[test]
fn an_empty_plan_is_rejected() {
    let (_, snapshot, mut plan) = base();
    plan.tasks.clear();
    plan.milestones.clear();
    plan.summary = " ".into();
    let report = check(&plan, &snapshot);
    assert_eq!(
        report
            .errors
            .iter()
            .filter(|e| e.code == IssueCode::EmptyPlan)
            .count(),
        2
    );
    assert!(report.has_error(IssueCode::MissingText));
}

#[test]
fn owners_must_exist_and_be_employed() {
    let (_, snapshot, mut plan) = base();
    let stranger = EmployeeId::new();
    task(&mut plan, "sync")
        .suggested_owner
        .as_mut()
        .unwrap()
        .employee_id = Some(stranger);
    let report = check(&plan, &snapshot);
    assert!(
        error(&report, IssueCode::UnknownOwner)
            .message
            .contains(&stranger.to_string())
    );

    let (team, snapshot, mut plan) = base();
    task(&mut plan, "sync")
        .suggested_owner
        .as_mut()
        .unwrap()
        .employee_id = Some(team.dan);
    assert!(
        error(&check(&plan, &snapshot), IssueCode::OwnerNotEmployed)
            .message
            .contains("Dan")
    );

    // No owner at all is allowed, and flagged for the reviewer.
    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").suggested_owner = None;
    let report = check(&plan, &snapshot);
    assert!(report.is_valid());
    assert!(report.has_warning(IssueCode::Unowned));
}

#[test]
fn required_tools_must_be_within_what_the_owner_may_use() {
    // Cy (QA) may not write files.
    let (team, snapshot, mut plan) = base();
    let t = task(&mut plan, "sync");
    t.suggested_owner = Some(SuggestedOwner {
        employee_id: Some(team.cy),
        role: None,
        skills: vec![],
        reason: String::new(),
        resolved_by: None,
    });
    let report = check(&plan, &snapshot);
    let e = error(&report, IssueCode::ToolNotPermitted);
    assert!(
        e.message.contains("'fs.write'") && e.message.contains("Cy"),
        "{}",
        e.message
    );

    // An unowned task may only need tools somebody employed has.
    let (_, snapshot, mut plan) = base();
    let t = task(&mut plan, "sync");
    t.suggested_owner = None;
    t.required_tools = vec!["deploy".into()];
    assert!(
        error(&check(&plan, &snapshot), IssueCode::ToolUnavailable)
            .message
            .contains("'deploy'")
    );

    // The company's allow-list is honoured too.
    let (_, mut snapshot, mut plan) = base();
    snapshot.profile.allowed_tools = Some(vec!["fs.read".into()]);
    task(&mut plan, "sync").suggested_owner = None;
    assert!(check(&plan, &snapshot).has_error(IssueCode::ToolUnavailable));

    // The resolver never proposes someone who lacks a required tool.
    let (_, snapshot, mut plan) = base();
    let t = task(&mut plan, "e2e");
    t.required_tools = vec!["fs.write".into()];
    t.suggested_owner.as_mut().unwrap().employee_id = None;
    resolve_plan(&mut plan, OBJECTIVE, &snapshot, &Default::default());
    assert_eq!(plan.task("e2e").unwrap().owner_id(), None);
    assert!(check(&plan, &snapshot).has_warning(IssueCode::Unowned));
}

#[test]
fn sensitive_tasks_need_human_approval_with_a_reason() {
    for (title, what) in [
        (
            "Grant the build agent admin access to the signing server",
            "permissions",
        ),
        ("Hire two contractors for the sync backend", "hires"),
        ("Disable the sandbox for faster builds", "security"),
    ] {
        let (_, snapshot, mut plan) = base();
        task(&mut plan, "sync").title = title.into();
        let report = check(&plan, &snapshot);
        let e = error(&report, IssueCode::SensitiveWithoutApproval);
        assert_eq!(e.subject, "task 'sync'");
        assert!(e.message.contains(what), "{title}: {}", e.message);

        // Flagged without a reason is still an error.
        task(&mut plan, "sync").needs_human_approval = true;
        let report = check(&plan, &snapshot);
        assert!(!report.has_error(IssueCode::SensitiveWithoutApproval));
        assert!(report.has_error(IssueCode::ApprovalWithoutReason));

        task(&mut plan, "sync").approval_reason = Some("Changes who can do what".into());
        let report = check(&plan, &snapshot);
        assert!(report.is_valid(), "{:#?}", report.errors);
        assert!(report.has_warning(IssueCode::NeedsHumanApproval));
    }
}

#[test]
fn estimates_need_a_basis_a_sane_value_and_one_unit() {
    let estimate = |value: f64, unit, basis: &str| {
        Some(Estimate {
            value,
            unit,
            basis: basis.into(),
        })
    };

    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").estimate = estimate(5.0, EstimateUnit::Days, "");
    assert!(check(&plan, &snapshot).has_error(IssueCode::EstimateWithoutBasis));

    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").estimate =
        estimate(-1.0, EstimateUnit::Days, "The editor task took three days");
    assert!(check(&plan, &snapshot).has_error(IssueCode::InvalidEstimate));

    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").estimate =
        estimate(3.0, EstimateUnit::Days, "The editor task took three days");
    task(&mut plan, "e2e").estimate = estimate(
        8.0,
        EstimateUnit::Hours,
        "Two test scenarios at four hours each",
    );
    assert_eq!(
        error(&check(&plan, &snapshot), IssueCode::MixedEstimateUnits).related,
        vec!["sync", "e2e"]
    );

    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync").estimate =
        estimate(90.0, EstimateUnit::Days, "The editor task took three days");
    let report = check(&plan, &snapshot);
    assert!(report.is_valid());
    assert!(report.has_warning(IssueCode::LargeEstimate));
}

#[test]
fn questions_and_staffing_gaps_must_refer_to_real_tasks() {
    let (_, snapshot, mut plan) = base();
    plan.open_questions.push(OpenQuestion {
        key: "q1".into(),
        question: "Which sync backend should be used?".into(),
        blocks: vec!["sync".into(), "nope".into()],
        answer: None,
    });
    plan.staffing_gaps.push(StaffingGap {
        skill: "rust".into(),
        needed_by: vec!["missing".into()],
        suggestion: "Hire".into(),
    });
    let report = check(&plan, &snapshot);
    assert_eq!(
        report
            .errors
            .iter()
            .filter(|e| e.code == IssueCode::UnknownTaskReference)
            .count(),
        2
    );
    // Somebody already has rust.
    assert!(report.has_warning(IssueCode::UnneededStaffingGap));
}

#[test]
fn skills_nobody_has_become_staffing_gaps_not_hires() {
    let (_, snapshot, mut plan) = base();
    task(&mut plan, "sync")
        .required_skills
        .push("cryptography".into());
    // Unresolved, the gap is missing and that is an error.
    assert!(
        error(&check(&plan, &snapshot), IssueCode::MissingStaffingGap)
            .message
            .contains("cryptography")
    );

    resolve_plan(&mut plan, OBJECTIVE, &snapshot, &Default::default());
    let gap = plan
        .staffing_gaps
        .iter()
        .find(|g| g.skill == "cryptography")
        .unwrap();
    assert_eq!(gap.needed_by, vec!["sync"]);
    assert!(gap.suggestion.contains("not a hire"));
    assert!(check(&plan, &snapshot).is_valid());
    // The gap created no task.
    assert_eq!(plan.tasks.len(), 3);
}

#[test]
fn granularity_problems_are_warnings() {
    let (_, snapshot, mut plan) = base();
    let t = task(&mut plan, "sync");
    t.title = "x".repeat(130);
    t.description = "short".into();
    t.acceptance_criteria = (0..9)
        .map(|i| format!("Scenario {i} of the sync test suite passes on two devices"))
        .collect();
    t.acceptance_criteria
        .push("Scenario 0 of the sync test suite passes on two devices".into());
    let report = check(&plan, &snapshot);
    assert!(report.is_valid(), "{:#?}", report.errors);
    for code in [
        IssueCode::LongTitle,
        IssueCode::ThinDescription,
        IssueCode::TooManyCriteria,
        IssueCode::DuplicateCriterion,
    ] {
        assert!(
            report.has_warning(code),
            "{code:?} missing from {:#?}",
            report.warnings
        );
    }
}

#[test]
fn model_output_is_parsed_strictly() {
    let (team, _) = team();
    let mut value = crate::common::plan_json(&team);
    value["tasks"][0]["grant_permissions"] = serde_json::json!(["admin"]);
    let err = serde_json::from_value::<Plan>(value)
        .unwrap_err()
        .to_string();
    assert!(err.contains("unknown field `grant_permissions`"), "{err}");

    let mut value = crate::common::plan_json(&team);
    value["tasks"][0]["priority"] = serde_json::json!("urgent");
    assert!(serde_json::from_value::<Plan>(value).is_err());

    let mut value = crate::common::plan_json(&team);
    value["tasks"][0]
        .as_object_mut()
        .unwrap()
        .remove("acceptance_criteria");
    assert!(
        serde_json::from_value::<Plan>(value)
            .unwrap_err()
            .to_string()
            .contains("acceptance_criteria")
    );
}
