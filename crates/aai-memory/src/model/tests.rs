use super::*;

#[test]
fn scope_roundtrips_through_storage_parts() {
    let scopes = [
        Scope::Employee(EmployeeId::new()),
        Scope::Department(DepartmentId::new()),
        Scope::Company(CompanyId::new()),
        Scope::Project(ProjectId::new()),
        Scope::Task(TaskId::new()),
        Scope::Shared(CompanyId::new()),
    ];
    for s in scopes {
        assert_eq!(Scope::from_parts(s.level(), &s.id_string()), Some(s));
    }
    assert_eq!(
        Scope::from_parts("galaxy", &Uuid::now_v7().to_string()),
        None
    );
}

#[test]
fn company_and_shared_scopes_are_distinct() {
    let c = CompanyId::new();
    assert_ne!(Scope::Company(c), Scope::Shared(c));
    assert_ne!(Scope::Company(c).level(), Scope::Shared(c).level());
}

#[test]
fn kind_names_match_serde() {
    for k in Kind::ALL {
        assert_eq!(serde_json::to_value(k).unwrap(), k.as_str());
        assert_eq!(Kind::parse(k.as_str()), Some(k));
    }
}

#[test]
fn tags_are_normalised() {
    assert_eq!(
        normalise_tags([" Rust ", "db", "rust", ""]),
        vec!["db".to_string(), "rust".to_string()]
    );
}
