use super::*;
use crate::model::TaskSpec;
use crate::status::Priority;
use chrono::{DateTime, Duration, Utc};

fn task(title: &str, priority: Priority, skills: &[&str]) -> Task {
    let now = Utc::now();
    Task {
        id: TaskId::new(),
        company: CompanyId::new(),
        project: None,
        parent: None,
        department: None,
        assignee: None,
        title: title.into(),
        description: String::new(),
        priority,
        status: TaskStatus::Ready,
        status_reason: None,
        spec: TaskSpec {
            required_skills: skills.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        },
        result: None,
        deadline: None,
        created_at: now,
        updated_at: now,
        completed_at: None,
        milestone: None,
        category: Default::default(),
        phase: None,
        custom_status: None,
        responsible_manager: None,
        progress_note: None,
        started_at: None,
        status_changed_at: None,
        active_micros: 0,
        rank: 0,
        pause: None,
    }
}

fn person(skills: &[&str], max: u32) -> Candidate {
    Candidate {
        employee: EmployeeId::new(),
        department: None,
        skills: skills.iter().map(|s| s.to_string()).collect(),
        tools: vec![],
        capabilities: vec![],
        available: true,
        max_concurrent_tasks: max,
        external_load: 0,
    }
}

fn at(t: &mut Task, created: DateTime<Utc>) {
    t.created_at = created;
}

#[test]
fn orders_by_priority_then_deadline_then_age() {
    let base = Utc::now();
    let mut low_old = task("low old", Priority::Low, &[]);
    at(&mut low_old, base - Duration::days(30));
    let mut normal_late = task("normal, late deadline", Priority::Normal, &[]);
    normal_late.deadline = Some(base + Duration::days(9));
    let mut normal_soon = task("normal, soon", Priority::Normal, &[]);
    normal_soon.deadline = Some(base + Duration::days(1));
    let mut normal_none_old = task("normal, no deadline, old", Priority::Normal, &[]);
    at(&mut normal_none_old, base - Duration::days(5));
    let mut normal_none_new = task("normal, no deadline, new", Priority::Normal, &[]);
    at(&mut normal_none_new, base - Duration::days(1));
    let critical = task("critical", Priority::Critical, &[]);

    let tasks = vec![
        low_old,
        normal_none_new,
        normal_late,
        critical,
        normal_none_old,
        normal_soon,
    ];
    let worker = person(&[], 10);
    let plan = plan_assignments(&tasks, &[worker], &HashMap::new(), 10);
    let titles: Vec<&str> = plan
        .iter()
        .map(|p| {
            tasks
                .iter()
                .find(|t| t.id == p.task)
                .unwrap()
                .title
                .as_str()
        })
        .collect();
    assert_eq!(
        titles,
        vec![
            "critical",
            "normal, soon",
            "normal, late deadline",
            "normal, no deadline, old",
            "normal, no deadline, new",
            "low old"
        ]
    );
}

#[test]
fn prefers_skill_coverage_and_reports_gaps() {
    let t = task("build api", Priority::Normal, &["Rust", "sql", "docs"]);
    let generalist = person(&["rust"], 5);
    let expert = person(&["RUST", " SQL "], 5);
    let outsider = person(&["marketing"], 5);
    let plan = plan_assignments(
        std::slice::from_ref(&t),
        &[generalist, expert.clone(), outsider],
        &HashMap::new(),
        5,
    );
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].employee, expert.employee);
    assert!((plan[0].skill_coverage - 2.0 / 3.0).abs() < 1e-9);
    assert_eq!(plan[0].missing_skills, vec!["docs".to_string()]);
}

#[test]
fn nobody_with_a_relevant_skill_means_no_assignment() {
    let t = task("compose symphony", Priority::Critical, &["music"]);
    let plan = plan_assignments(&[t], &[person(&["rust"], 5)], &HashMap::new(), 5);
    assert!(
        plan.is_empty(),
        "a task is never forced on an unqualified employee"
    );
}

#[test]
fn spreads_work_fairly_among_equals() {
    let tasks: Vec<Task> = (0..6)
        .map(|i| task(&format!("t{i}"), Priority::Normal, &["rust"]))
        .collect();
    let team = [
        person(&["rust"], 4),
        person(&["rust"], 4),
        person(&["rust"], 4),
    ];
    let plan = plan_assignments(&tasks, &team, &HashMap::new(), 10);
    assert_eq!(plan.len(), 6);
    for member in &team {
        assert_eq!(
            plan.iter()
                .filter(|p| p.employee == member.employee)
                .count(),
            2
        );
    }
}

#[test]
fn existing_workload_and_relative_capacity_steer_the_choice() {
    let busy = person(&["rust"], 4);
    let idle = person(&["rust"], 4);
    let workload = HashMap::from([(busy.employee, 3)]);
    let t = task("t", Priority::Normal, &["rust"]);
    let plan = plan_assignments(
        std::slice::from_ref(&t),
        &[busy.clone(), idle.clone()],
        &workload,
        1,
    );
    assert_eq!(plan[0].employee, idle.employee);
    assert_eq!(plan[0].load_after, 1);

    // 2 of 10 is a lighter load than 1 of 2.
    let big = person(&["rust"], 10);
    let small = person(&["rust"], 2);
    let workload = HashMap::from([(big.employee, 2), (small.employee, 1)]);
    let plan = plan_assignments(&[t], &[small, big.clone()], &workload, 1);
    assert_eq!(plan[0].employee, big.employee);
}

#[test]
fn capacity_is_never_exceeded() {
    let tasks: Vec<Task> = (0..10)
        .map(|i| task(&format!("t{i}"), Priority::Normal, &[]))
        .collect();
    let a = person(&[], 2);
    let mut b = person(&[], 3);
    b.external_load = 1;
    let zero = person(&[], 0);
    let workload = HashMap::from([(a.employee, 1)]);
    let plan = plan_assignments(&tasks, &[a.clone(), b.clone(), zero.clone()], &workload, 10);
    assert_eq!(plan.iter().filter(|p| p.employee == a.employee).count(), 1);
    assert_eq!(plan.iter().filter(|p| p.employee == b.employee).count(), 2);
    assert_eq!(
        plan.iter().filter(|p| p.employee == zero.employee).count(),
        0
    );
    assert_eq!(
        plan.len(),
        3,
        "remaining tasks stay unassigned rather than overloading anyone"
    );
    assert!(plan.iter().all(|p| p.load_after <= p.max_concurrent_tasks));
}

#[test]
fn no_duplicate_assignments_even_with_duplicate_inputs() {
    let t = task("once", Priority::Normal, &[]);
    let p = person(&[], 5);
    let plan = plan_assignments(
        &[t.clone(), t.clone()],
        &[p.clone(), p.clone()],
        &HashMap::new(),
        10,
    );
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].load_after, 1);
}

#[test]
fn unavailable_assigned_and_non_ready_are_skipped() {
    let mut off = person(&[], 5);
    off.available = false;
    let on = person(&[], 5);
    let ready = task("ready", Priority::Normal, &[]);
    let mut owned = task("owned", Priority::Critical, &[]);
    owned.assignee = Some(EmployeeId::new());
    let mut planned = task("planned", Priority::Critical, &[]);
    planned.status = TaskStatus::Planned;
    let plan = plan_assignments(
        &[owned, planned, ready.clone()],
        &[off, on.clone()],
        &HashMap::new(),
        10,
    );
    assert_eq!(plan.len(), 1);
    assert_eq!((plan[0].task, plan[0].employee), (ready.id, on.employee));
}

#[test]
fn department_tools_and_capabilities_are_hard_requirements() {
    let eng = DepartmentId::new();
    let mut t = task("deploy", Priority::Normal, &[]);
    t.department = Some(eng);
    t.spec.required_tools = vec!["Shell".into()];
    t.spec.required_capabilities = vec!["vision".into()];

    let wrong_dept = Candidate {
        tools: vec!["shell".into()],
        capabilities: vec!["vision".into()],
        ..person(&[], 5)
    };
    let no_tool = Candidate {
        department: Some(eng),
        capabilities: vec!["vision".into()],
        ..person(&[], 5)
    };
    let no_cap = Candidate {
        department: Some(eng),
        tools: vec!["shell".into()],
        ..person(&[], 5)
    };
    let fit = Candidate {
        department: Some(eng),
        tools: vec!["shell".into(), "browser".into()],
        capabilities: vec!["Vision".into()],
        ..person(&[], 5)
    };
    let plan = plan_assignments(
        std::slice::from_ref(&t),
        &[wrong_dept.clone(), no_tool.clone(), no_cap.clone()],
        &HashMap::new(),
        5,
    );
    assert!(plan.is_empty());
    let plan = plan_assignments(
        &[t],
        &[wrong_dept, no_tool, no_cap, fit.clone()],
        &HashMap::new(),
        5,
    );
    assert_eq!(plan[0].employee, fit.employee);
}

#[test]
fn limit_caps_the_plan_and_keeps_the_most_urgent() {
    let low = task("low", Priority::Low, &[]);
    let high = task("high", Priority::High, &[]);
    let plan = plan_assignments(&[low, high.clone()], &[person(&[], 5)], &HashMap::new(), 1);
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].task, high.id);
    assert!(plan_assignments(&[high], &[person(&[], 5)], &HashMap::new(), 0).is_empty());
}
