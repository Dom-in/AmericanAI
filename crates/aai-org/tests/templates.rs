//! Integration tests for building companies from templates.

mod common;

use aai_core::EventKind;
use aai_core::id::{DepartmentId, EmployeeId};
use aai_org::templates::{
    self, AMERICASM_DEV, GAME_STUDIO, RESEARCH_LAB, SOFTWARE_STUDIO, SOLO_FOUNDER,
};
use aai_org::{
    CompanyPolicy, CompanyTemplate, Department, Employee, EmploymentStatus, InstantiatedCompany,
    OrgError, RoleKind, TemplateOptions,
};
use common::Harness;
use std::collections::{HashMap, HashSet};

/// Check every structural promise of template instantiation against the database.
async fn assert_valid_org(h: &Harness, template: &CompanyTemplate, built: &InstantiatedCompany) {
    let company = built.company.id;
    let employees = h.org.list_employees(company, true).await.unwrap();
    let departments = h.org.list_departments(company).await.unwrap();
    assert_eq!(
        employees, built.employees,
        "{}: returned employees match the stored ones",
        template.id
    );
    assert_eq!(departments, built.departments);
    assert_eq!(employees.len(), template.headcount());
    assert_eq!(departments.len(), template.all_departments().len());

    let by_id: HashMap<EmployeeId, &Employee> = employees.iter().map(|e| (e.id, e)).collect();
    let dept_by_id: HashMap<DepartmentId, &Department> =
        departments.iter().map(|d| (d.id, d)).collect();

    // Exactly one CEO, at the top, with no manager and no department.
    let ceos: Vec<&Employee> = employees
        .iter()
        .filter(|e| e.role_kind == RoleKind::Ceo)
        .collect();
    assert_eq!(ceos.len(), 1);
    let ceo = ceos[0];
    assert_eq!((ceo.manager_id, ceo.department_id), (None, None));
    assert_eq!(ceo.title, template.ceo.title);

    for e in &employees {
        assert_eq!(e.status, EmploymentStatus::Available);
        assert_eq!(e.company_id, company);
        assert!(!e.name.is_empty() && !e.profile.avatar.is_empty());
        assert!(!e.profile.skills.is_empty() && !e.profile.tool_permissions.is_empty());
        if e.id != ceo.id {
            let manager = by_id[&e.manager_id.expect("everyone but the CEO has a manager")];
            assert!(manager.role_kind.can_manage());
            assert!(manager.role_kind.rank() >= e.role_kind.rank());
            let dept = dept_by_id[&e
                .department_id
                .expect("everyone but the CEO has a department")];
            let head = dept.head_id.expect("every department has a head");
            if e.id == head {
                // A head reports to the parent department's head, or to the CEO.
                let expected = match dept.parent_id {
                    Some(parent) => dept_by_id[&parent].head_id.unwrap(),
                    None => ceo.id,
                };
                assert_eq!(e.manager_id, Some(expected), "{} / {}", dept.name, e.title);
            } else {
                assert_eq!(e.role_kind, RoleKind::Specialist);
                assert_eq!(e.manager_id, Some(head), "{} / {}", dept.name, e.title);
            }
        }
    }
    for d in &departments {
        let head = by_id[&d.head_id.expect("head appointed")];
        assert_eq!(
            head.department_id,
            Some(d.id),
            "the head of {} works in it",
            d.name
        );
    }
    let names: HashSet<&str> = employees.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names.len(), employees.len(), "persona names are distinct");

    // The org chart is a single tree containing everyone exactly once.
    let chart = h.org.org_chart(company).await.unwrap();
    assert_eq!(chart.roots.len(), 1);
    assert_eq!(chart.roots[0].employee.id, ceo.id);
    assert_eq!(chart.roots[0].span, employees.len() - 1);
    let nodes = chart.roots[0].flatten();
    let seen: HashSet<EmployeeId> = nodes.iter().map(|n| n.employee.id).collect();
    assert_eq!(
        (nodes.len(), seen.len()),
        (employees.len(), employees.len())
    );
    assert_eq!(h.org.span(ceo.id).await.unwrap().len(), employees.len() - 1);
    for e in &employees {
        let chain = h.org.chain_of_command(e.id).await.unwrap();
        if e.id != ceo.id {
            assert_eq!(
                chain.last().unwrap().id,
                ceo.id,
                "every chain of command ends at the CEO"
            );
        }
    }

    let stats = h.org.company_stats(company).await.unwrap();
    assert_eq!(stats.headcount, employees.len());
    assert_eq!(
        stats.by_status[&EmploymentStatus::Available],
        employees.len()
    );
    assert_eq!(stats.by_role[&RoleKind::Ceo], 1);
    assert_eq!(
        stats
            .by_department
            .iter()
            .map(|d| d.headcount)
            .sum::<usize>(),
        employees.len()
    );
}

#[tokio::test]
async fn every_builtin_template_builds_a_valid_organisation() {
    let h = Harness::new().await;
    for id in [
        SOFTWARE_STUDIO,
        GAME_STUDIO,
        RESEARCH_LAB,
        SOLO_FOUNDER,
        AMERICASM_DEV,
    ] {
        let template = templates::find(id).unwrap();
        let built = h
            .org
            .create_company_from_template(id, TemplateOptions::default())
            .await
            .unwrap();
        assert_eq!(built.company.name, template.name);
        assert_eq!(built.company.mission, template.mission);
        assert_valid_org(&h, &template, &built).await;
    }
    assert_eq!(h.org.list_companies().await.unwrap().len(), 5);
}

#[tokio::test]
async fn software_studio_matches_the_specification() {
    let mut h = Harness::new().await;
    let built = h
        .org
        .create_company_from_template(
            SOFTWARE_STUDIO,
            TemplateOptions {
                name: Some("Northwind Software".into()),
                mission: Some("Build the thing".into()),
                monthly_budget_usd: Some(500.0),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(built.company.name, "Northwind Software");
    assert_eq!(built.company.mission, "Build the thing");
    assert_eq!(built.company.monthly_budget_usd, Some(500.0));
    assert_eq!(built.employees.len(), 27);

    let dept_names: Vec<&str> = built.departments.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        dept_names,
        [
            "Research",
            "Development",
            "Quality Assurance",
            "Design",
            "Operations",
            "Security",
            "Documentation"
        ]
    );
    let ceo = &built.employees[0];
    assert_eq!(ceo.role_kind, RoleKind::Ceo);

    let titles_in = |dept: &str| -> Vec<&str> {
        let d = built.departments.iter().find(|d| d.name == dept).unwrap();
        built
            .employees
            .iter()
            .filter(|e| e.department_id == Some(d.id))
            .map(|e| e.title.as_str())
            .collect()
    };
    assert_eq!(
        titles_in("Development"),
        [
            "Director of Development",
            "Rust Developer",
            "Frontend Developer",
            "Backend Developer",
            "Database Engineer",
            "DevOps Engineer"
        ]
    );
    assert_eq!(
        titles_in("Quality Assurance"),
        [
            "Director of Quality Assurance",
            "Manual Tester",
            "Automated Tester",
            "Performance Tester",
            "Regression Tester"
        ]
    );

    // Specialist -> director -> CEO, and the director heads the department.
    let dev = built
        .departments
        .iter()
        .find(|d| d.name == "Development")
        .unwrap();
    let director = built
        .employees
        .iter()
        .find(|e| e.title == "Director of Development")
        .unwrap();
    let rust_dev = built
        .employees
        .iter()
        .find(|e| e.title == "Rust Developer")
        .unwrap();
    assert_eq!(dev.head_id, Some(director.id));
    assert_eq!(director.role_kind, RoleKind::Director);
    assert_eq!(director.manager_id, Some(ceo.id));
    assert_eq!(rust_dev.manager_id, Some(director.id));
    assert!(
        rust_dev
            .profile
            .skills
            .iter()
            .any(|s| s.name == "Rust" && s.level == 5)
    );
    assert!(rust_dev.profile.has_tool(aai_org::tools::GIT));
    assert!(!rust_dev.profile.responsibilities.is_empty());
    assert!(!rust_dev.profile.personality.communication_style.is_empty());
    let chain: Vec<EmployeeId> = h
        .org
        .chain_of_command(rust_dev.id)
        .await
        .unwrap()
        .iter()
        .map(|e| e.id)
        .collect();
    assert_eq!(chain, vec![director.id, ceo.id]);

    // One event for the company, one per department, one per hire - all after the commit.
    let events = h.drain_events();
    assert_eq!(events[0].kind, EventKind::CompanyCreated);
    assert!(
        events[0].summary.contains("Northwind Software")
            && events[0].summary.contains("27 employees")
    );
    assert_eq!(events[0].payload["template_id"], SOFTWARE_STUDIO);
    assert_eq!(
        events[0].payload["company_id"],
        built.company.id.to_string()
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == EventKind::DepartmentCreated)
            .count(),
        7
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == EventKind::EmployeeHired)
            .count(),
        27
    );
    assert_eq!(events.len(), 1 + 7 + 27);
}

#[tokio::test]
async fn nested_departments_link_to_their_parents() {
    let h = Harness::new().await;
    let built = h
        .org
        .create_company_from_template(GAME_STUDIO, TemplateOptions::default())
        .await
        .unwrap();
    let engineering = built
        .departments
        .iter()
        .find(|d| d.name == "Engineering")
        .unwrap();
    let tools = built
        .departments
        .iter()
        .find(|d| d.name == "Tools & Pipeline")
        .unwrap();
    assert_eq!(tools.parent_id, Some(engineering.id));
    let lead = built
        .employees
        .iter()
        .find(|e| e.title == "Tools Lead")
        .unwrap();
    let build_engineer = built
        .employees
        .iter()
        .find(|e| e.title == "Build Engineer")
        .unwrap();
    assert_eq!(lead.role_kind, RoleKind::Manager);
    assert_eq!(lead.manager_id, engineering.head_id);
    assert_eq!(build_engineer.manager_id, Some(lead.id));
    assert_eq!(tools.head_id, Some(lead.id));
}

#[tokio::test]
async fn a_template_that_does_not_fit_the_policy_creates_nothing() {
    let mut h = Harness::new().await;
    let cases = [
        CompanyPolicy {
            max_employees: 10,
            ..Default::default()
        },
        CompanyPolicy {
            max_employees_per_department: 3,
            ..Default::default()
        },
        CompanyPolicy {
            allowed_tools: vec![aai_org::tools::FS_READ.into()],
            ..Default::default()
        },
    ];
    for policy in cases {
        let options = TemplateOptions {
            policy: Some(policy),
            ..Default::default()
        };
        let r = h
            .org
            .create_company_from_template(SOFTWARE_STUDIO, options)
            .await;
        assert!(
            matches!(
                r,
                Err(OrgError::PolicyLimit(_) | OrgError::PermissionDenied(_))
            ),
            "{r:?}"
        );
    }
    let unknown = h
        .org
        .create_company_from_template("no_such_template", TemplateOptions::default())
        .await;
    assert!(matches!(unknown, Err(OrgError::TemplateNotFound(id)) if id == "no_such_template"));
    let blank = TemplateOptions {
        name: Some("  ".into()),
        ..Default::default()
    };
    assert!(matches!(
        h.org
            .create_company_from_template(SOLO_FOUNDER, blank)
            .await,
        Err(OrgError::Invalid(_))
    ));

    assert!(h.org.list_companies().await.unwrap().is_empty());
    assert!(h.drain_events().is_empty());
}

#[tokio::test]
async fn a_failure_midway_rolls_the_whole_company_back() {
    let h = Harness::new().await;
    // Passes up-front validation, but the second department's member has an invalid skill level,
    // which is only detected when that employee is hired - after earlier rows were written.
    let mut template = templates::find(RESEARCH_LAB).unwrap();
    template.departments[1].members[0].skills[0].level = 9;
    let r = h
        .org
        .instantiate_template(&template, TemplateOptions::default())
        .await;
    assert!(matches!(r, Err(OrgError::Invalid(_))), "{r:?}");
    assert!(
        h.org.list_companies().await.unwrap().is_empty(),
        "the transaction was rolled back"
    );

    // The connection is usable afterwards and the pristine template still works.
    let ok = h
        .org
        .create_company_from_template(RESEARCH_LAB, TemplateOptions::default())
        .await
        .unwrap();
    assert_eq!(
        h.org
            .list_employees(ok.company.id, false)
            .await
            .unwrap()
            .len(),
        ok.employees.len()
    );
}

#[tokio::test]
async fn custom_templates_and_fixed_names_are_supported() {
    let h = Harness::new().await;
    let mut template = templates::find(SOLO_FOUNDER).unwrap();
    template.id = "custom".into();
    template.name = "Custom Co".into();
    template.ceo.name = Some("Dominic".into());
    // Templates are plain data: they survive a JSON round trip (e.g. user-supplied files).
    let template: CompanyTemplate =
        serde_json::from_str(&serde_json::to_string(&template).unwrap()).unwrap();
    let built = h
        .org
        .instantiate_template(&template, TemplateOptions::default())
        .await
        .unwrap();
    assert_eq!(built.company.name, "Custom Co");
    assert_eq!(built.employees.len(), 1);
    assert_eq!(built.employees[0].name, "Dominic");
    assert!(built.departments.is_empty());

    // A solo founder company can then grow by ordinary hires.
    let dept = h.department(built.company.id, "Engineering").await;
    let dev = h
        .hire(
            built.company.id,
            "Dev",
            RoleKind::Specialist,
            Some(dept.id),
            Some(built.employees[0].id),
        )
        .await;
    assert_eq!(
        h.org.direct_reports(built.employees[0].id).await.unwrap()[0].id,
        dev.id
    );
}
