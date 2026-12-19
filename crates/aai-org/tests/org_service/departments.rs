//! Departments: creation, heads and deletion.

use super::*;

#[tokio::test]
async fn department_create_rename_and_uniqueness() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Development").await;
    let backend = h.sub_department(c.id, dev.id, "Backend").await;
    assert_eq!(backend.parent_id, Some(dev.id));
    assert_eq!(
        ids_of(&h.org.list_departments(c.id).await.unwrap()),
        vec![dev.id, backend.id]
    );
    h.drain_events();

    // Names are unique per company, ignoring case - but free in another company.
    let dup = h
        .org
        .create_department(NewDepartment::new(c.id, "development"))
        .await;
    assert!(matches!(dup, Err(OrgError::Conflict(_))));
    h.department(other.id, "Development").await;

    assert!(matches!(
        h.org.create_department(NewDepartment::new(c.id, " ")).await,
        Err(OrgError::Invalid(_))
    ));
    let no_company = h
        .org
        .create_department(NewDepartment::new(CompanyId::new(), "X"))
        .await;
    assert!(matches!(no_company, Err(OrgError::CompanyNotFound(_))));
    let foreign_parent = h
        .org
        .create_department(NewDepartment {
            parent_id: Some(dev.id),
            ..NewDepartment::new(other.id, "Sub")
        })
        .await;
    assert!(
        matches!(foreign_parent, Err(OrgError::Invalid(_))),
        "a parent must be in the same company"
    );
    h.drain_events();

    let renamed = h
        .org
        .rename_department(dev.id, " Engineering ")
        .await
        .unwrap();
    assert_eq!(renamed.name, "Engineering");
    assert_eq!(
        h.org.get_department(dev.id).await.unwrap().name,
        "Engineering"
    );
    let events = h.drain_events();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, EventKind::CompanyUpdated);
    assert_eq!(events[0].payload["department_id"], dev.id.to_string());
    assert!(events[0].summary.contains("Development") && events[0].summary.contains("Engineering"));

    assert!(matches!(
        h.org.rename_department(backend.id, "ENGINEERING").await,
        Err(OrgError::Conflict(_))
    ));
    assert!(matches!(
        h.org.rename_department(DepartmentId::new(), "X").await,
        Err(OrgError::DepartmentNotFound(_))
    ));
    // Renaming to its own name (even with different case) is allowed.
    assert_eq!(
        h.org
            .rename_department(dev.id, "engineering")
            .await
            .unwrap()
            .name,
        "engineering"
    );
}

fn ids_of(list: &[aai_org::Department]) -> Vec<DepartmentId> {
    list.iter().map(|d| d.id).collect()
}

#[tokio::test]
async fn department_head_must_be_an_eligible_employee_of_the_company() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let other = h.company("Other", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let director = h
        .hire(c.id, "Dir", RoleKind::Director, Some(dev.id), None)
        .await;
    let specialist = h
        .hire(
            c.id,
            "Spec",
            RoleKind::Specialist,
            Some(dev.id),
            Some(director.id),
        )
        .await;
    let outsider = h
        .hire(other.id, "Out", RoleKind::Director, None, None)
        .await;
    h.drain_events();

    let headed = h
        .org
        .set_department_head(dev.id, Some(director.id))
        .await
        .unwrap();
    assert_eq!(headed.head_id, Some(director.id));
    assert_eq!(
        h.org.get_department(dev.id).await.unwrap().head_id,
        Some(director.id)
    );
    let events = h.drain_events();
    assert_eq!(events[0].kind, EventKind::CompanyUpdated);
    assert_eq!(events[0].payload["head_id"], director.id.to_string());

    let foreign = h.org.set_department_head(dev.id, Some(outsider.id)).await;
    assert!(
        matches!(&foreign, Err(OrgError::Invalid(m)) if m.contains("employee of the company")),
        "{foreign:?}"
    );
    assert!(matches!(
        h.org.set_department_head(dev.id, Some(specialist.id)).await,
        Err(OrgError::Invalid(_))
    ));
    assert!(matches!(
        h.org
            .set_department_head(dev.id, Some(EmployeeId::new()))
            .await,
        Err(OrgError::Invalid(_))
    ));
    assert_eq!(
        h.org.get_department(dev.id).await.unwrap().head_id,
        Some(director.id),
        "failed attempts change nothing"
    );

    assert_eq!(
        h.org
            .set_department_head(dev.id, None)
            .await
            .unwrap()
            .head_id,
        None
    );
    h.org.retire_employee(director.id).await.unwrap();
    assert!(matches!(
        h.org.set_department_head(dev.id, Some(director.id)).await,
        Err(OrgError::Conflict(_))
    ));
}

#[tokio::test]
async fn deleting_a_department_requires_it_to_be_empty_and_tidies_references() {
    let mut h = Harness::new().await;
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let dev = h.department(c.id, "Dev").await;
    let backend = h.sub_department(c.id, dev.id, "Backend").await;
    let storage = h.sub_department(c.id, backend.id, "Storage").await;
    let qa = h.department(c.id, "QA").await;
    let in_backend = h
        .hire(c.id, "B", RoleKind::Specialist, Some(backend.id), None)
        .await;
    let mut helper = new_employee(c.id, "Helper", RoleKind::Specialist, Some(qa.id), None);
    helper.profile.dotted_line_departments = vec![backend.id, dev.id];
    let helper = h.org.hire_employee(helper).await.unwrap();
    h.drain_events();

    let busy = h.org.delete_department(backend.id).await;
    assert!(
        matches!(&busy, Err(OrgError::Conflict(m)) if m.contains("1 employee")),
        "{busy:?}"
    );

    h.org
        .move_department(in_backend.id, Some(dev.id))
        .await
        .unwrap();
    h.drain_events();
    h.org.delete_department(backend.id).await.unwrap();
    assert_eq!(h.drain_kinds(), vec![EventKind::DepartmentDeleted]);
    assert!(matches!(
        h.org.get_department(backend.id).await,
        Err(OrgError::DepartmentNotFound(_))
    ));
    assert_eq!(
        h.org.get_department(storage.id).await.unwrap().parent_id,
        Some(dev.id),
        "children move up"
    );
    assert_eq!(
        h.org
            .get_employee(helper.id)
            .await
            .unwrap()
            .profile
            .dotted_line_departments,
        vec![dev.id]
    );

    // A department holding only retired employees can be deleted; they become unassigned.
    h.org.retire_employee(in_backend.id).await.unwrap();
    h.org.delete_department(storage.id).await.unwrap();
    h.org.delete_department(dev.id).await.unwrap();
    assert_eq!(
        h.org
            .get_employee(in_backend.id)
            .await
            .unwrap()
            .department_id,
        None
    );
}
