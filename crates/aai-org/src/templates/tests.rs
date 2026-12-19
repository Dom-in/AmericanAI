use super::*;

#[test]
fn builtin_templates_are_valid_under_the_default_policy() {
    let policy = CompanyPolicy::default();
    let templates = all();
    assert_eq!(templates.len(), 5);
    let mut ids = HashSet::new();
    for t in &templates {
        assert!(ids.insert(t.id.clone()), "duplicate template id {}", t.id);
        t.validate(&policy)
            .unwrap_or_else(|e| panic!("{}: {e}", t.id));
        for role in t.roles() {
            let ctx = format!("{} / {}", t.id, role.title);
            assert!(!role.description.is_empty(), "{ctx}: description");
            assert!(role.skills.len() >= 3, "{ctx}: skills");
            assert!(role.responsibilities.len() >= 2, "{ctx}: responsibilities");
            assert!(
                !role.personality.communication_style.is_empty(),
                "{ctx}: style"
            );
            assert!(!role.personality.traits.is_empty(), "{ctx}: traits");
            assert!(!role.tool_permissions.is_empty(), "{ctx}: tools");
            role.profile()
                .sanitized(&role.title)
                .unwrap_or_else(|e| panic!("{ctx}: {e}"));
        }
    }
}

#[test]
fn software_studio_has_the_specified_structure() {
    let t = find(SOFTWARE_STUDIO).unwrap();
    let depts: Vec<&str> = t.departments.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        depts,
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
    for d in &t.departments {
        assert_eq!(d.head.role_kind, RoleKind::Director, "{}", d.name);
        assert!(!d.members.is_empty(), "{}", d.name);
        assert!(
            d.members
                .iter()
                .all(|m| m.role_kind == RoleKind::Specialist)
        );
    }
    let titles = |name: &str| -> Vec<String> {
        let d = t.departments.iter().find(|d| d.name == name).unwrap();
        d.members.iter().map(|m| m.title.clone()).collect()
    };
    assert_eq!(
        titles("Development"),
        [
            "Rust Developer",
            "Frontend Developer",
            "Backend Developer",
            "Database Engineer",
            "DevOps Engineer"
        ]
    );
    assert_eq!(
        titles("Quality Assurance"),
        [
            "Manual Tester",
            "Automated Tester",
            "Performance Tester",
            "Regression Tester"
        ]
    );
}

#[test]
fn solo_founder_is_just_a_ceo() {
    let t = find(SOLO_FOUNDER).unwrap();
    assert_eq!(t.headcount(), 1);
    assert!(t.departments.is_empty());
    assert_eq!(t.ceo.role_kind, RoleKind::Ceo);
}

#[test]
fn nested_departments_are_listed_parents_first() {
    let t = find(GAME_STUDIO).unwrap();
    let names: Vec<&str> = t
        .all_departments()
        .iter()
        .map(|d| d.name.as_str())
        .collect();
    let parent = names.iter().position(|n| *n == "Engineering").unwrap();
    let child = names.iter().position(|n| *n == "Tools & Pipeline").unwrap();
    assert!(parent < child);
    assert_eq!(
        t.headcount(),
        1 + t
            .all_departments()
            .iter()
            .map(|d| d.headcount())
            .sum::<usize>()
    );
}

#[test]
fn validation_rejects_templates_that_do_not_fit_the_policy() {
    let t = find(SOFTWARE_STUDIO).unwrap();
    let small = CompanyPolicy {
        max_employees: 5,
        ..Default::default()
    };
    assert!(matches!(t.validate(&small), Err(OrgError::PolicyLimit(_))));
    let narrow = CompanyPolicy {
        max_employees_per_department: 2,
        ..Default::default()
    };
    assert!(matches!(t.validate(&narrow), Err(OrgError::PolicyLimit(_))));
    let no_tools = CompanyPolicy {
        allowed_tools: vec![tools::FS_READ.into()],
        ..Default::default()
    };
    assert!(matches!(
        t.validate(&no_tools),
        Err(OrgError::PermissionDenied(_))
    ));
}

#[test]
fn validation_rejects_malformed_trees() {
    let policy = CompanyPolicy::default();
    let base = find(SOFTWARE_STUDIO).unwrap();

    let mut t = base.clone();
    t.ceo.role_kind = RoleKind::Director;
    assert!(matches!(t.validate(&policy), Err(OrgError::Invalid(_))));

    let mut t = base.clone();
    t.departments[1].name = "research".into();
    assert!(
        matches!(t.validate(&policy), Err(OrgError::Invalid(m)) if m.contains("more than once"))
    );

    let mut t = base.clone();
    t.departments[0].head.role_kind = RoleKind::Specialist;
    assert!(matches!(t.validate(&policy), Err(OrgError::Invalid(_))));

    let mut t = base.clone();
    t.departments[0].members[0].role_kind = RoleKind::Ceo;
    assert!(matches!(t.validate(&policy), Err(OrgError::Invalid(m)) if m.contains("outranks")));
}

#[test]
fn templates_roundtrip_through_json() {
    for t in all() {
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<CompanyTemplate>(&json).unwrap(), t);
    }
    assert_eq!(catalog().len(), 5);
}
