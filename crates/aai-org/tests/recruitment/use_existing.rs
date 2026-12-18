//! Using an existing employee instead of hiring.

use super::*;

#[tokio::test]
async fn an_idle_employee_who_covers_the_skills_is_used_instead_of_hiring() {
    let f = fixture(CompanyPolicy::default()).await;
    let rust_request = |by: &Employee, skills: &[(&str, u8)]| RecruitmentRequest {
        required_skills: skills.iter().map(|(n, l)| Skill::new(*n, *l)).collect(),
        title: "Rust Developer".into(),
        ..f.request(Some(by), Some(&f.dev))
    };

    // Names are normalised and a higher level than required is a full match.
    let decision = f
        .recruiter
        .evaluate(rust_request(&f.dev_dir, &[("  rust ", 4), ("SQL", 3)]))
        .await
        .unwrap();
    let RecruitmentDecision::UseExisting {
        employee,
        match_score,
        skill_match,
    } = decision
    else {
        panic!("{decision:?}")
    };
    assert_eq!(employee.id, f.rustacean.id);
    assert_eq!(employee.department_name.as_deref(), Some("Development"));
    assert!((match_score - 1.0).abs() < 1e-9);
    assert!(skill_match.missing.is_empty());

    // Slightly below the required level still counts when the weighted score reaches 0.8:
    // Rust 5/5 + SQL 3/5 = 8/10.
    let decision = f
        .recruiter
        .evaluate(rust_request(&f.dev_dir, &[("Rust", 5), ("SQL", 5)]))
        .await
        .unwrap();
    let RecruitmentDecision::UseExisting {
        match_score,
        skill_match,
        ..
    } = decision
    else {
        panic!("{decision:?}")
    };
    assert!((match_score - 0.8).abs() < 1e-9);
    assert_eq!(skill_match.below_level, vec!["SQL".to_string()]);

    // A missing skill means no match, however good the rest is.
    let decision = f
        .recruiter
        .evaluate(rust_request(&f.dev_dir, &[("Rust", 5), ("Kubernetes", 1)]))
        .await
        .unwrap();
    assert!(
        matches!(decision, RecruitmentDecision::NeedsApproval { .. }),
        "{decision:?}"
    );

    // The requester can insist on a new hire (more capacity) - approval rules still apply.
    let mut insist = rust_request(&f.dev_dir, &[("Rust", 4)]);
    insist.allow_duplicate = true;
    assert!(matches!(
        f.recruiter.evaluate(insist).await.unwrap(),
        RecruitmentDecision::NeedsApproval { .. }
    ));

    // A different kind of role is not covered by a specialist.
    let mut manager_role = rust_request(&f.ceo, &[("Rust", 4)]);
    manager_role.role_kind = RoleKind::Manager;
    assert!(matches!(
        f.recruiter.evaluate(manager_role).await.unwrap(),
        RecruitmentDecision::NeedsApproval { .. }
    ));

    // No capacity: busy, suspended or retired employees are not offered.
    for status in [EmploymentStatus::Working, EmploymentStatus::Suspended] {
        f.h.org.change_status(f.rustacean.id, status).await.unwrap();
        let decision = f
            .recruiter
            .evaluate(rust_request(&f.dev_dir, &[("Rust", 4)]))
            .await
            .unwrap();
        assert!(
            matches!(decision, RecruitmentDecision::NeedsApproval { .. }),
            "{status}: {decision:?}"
        );
        if status == EmploymentStatus::Working {
            f.h.org
                .change_status(f.rustacean.id, EmploymentStatus::Available)
                .await
                .unwrap();
        }
    }
    f.h.org.retire_employee(f.rustacean.id).await.unwrap();
    let decision = f
        .recruiter
        .evaluate(rust_request(&f.dev_dir, &[("Rust", 4)]))
        .await
        .unwrap();
    assert!(
        matches!(decision, RecruitmentDecision::NeedsApproval { .. }),
        "{decision:?}"
    );
}

#[tokio::test]
async fn the_best_existing_match_wins_and_reuse_beats_capacity_limits() {
    let f = fixture(CompanyPolicy {
        max_employees: 7,
        ..Default::default()
    })
    .await;
    let c = f.company.id;
    let mut weaker = new_employee(
        c,
        "Junior",
        RoleKind::Specialist,
        Some(f.dev.id),
        Some(f.dev_dir.id),
    );
    weaker.profile = profile(&[("Rust", 4)], &[tools::FS_READ]);
    let weaker = f.h.org.hire_employee(weaker).await.unwrap();
    let mut qa_rust = new_employee(
        c,
        "Tester",
        RoleKind::Specialist,
        Some(f.qa.id),
        Some(f.qa_dir.id),
    );
    qa_rust.profile = profile(&[("Rust", 5)], &[tools::FS_READ]);
    let qa_rust = f.h.org.hire_employee(qa_rust).await.unwrap();
    assert_eq!(f.headcount().await, 7, "the company is now full");

    let request = |dept: &Department, level| RecruitmentRequest {
        required_skills: vec![Skill::new("Rust", level)],
        ..f.request(Some(&f.ceo), Some(dept))
    };
    let chosen = |d: RecruitmentDecision| match d {
        RecruitmentDecision::UseExisting { employee, .. } => employee.id,
        other => panic!("{other:?}"),
    };
    // Level 5 required: Rustacean and Tester score 1.0, Junior 0.8. Ties go to the requested department.
    assert_eq!(
        chosen(f.recruiter.evaluate(request(&f.dev, 5)).await.unwrap()),
        f.rustacean.id
    );
    assert_eq!(
        chosen(f.recruiter.evaluate(request(&f.qa, 5)).await.unwrap()),
        qa_rust.id
    );
    // With the two experts busy, the junior (0.8) is still good enough.
    f.h.org
        .change_status(f.rustacean.id, EmploymentStatus::Working)
        .await
        .unwrap();
    f.h.org
        .change_status(qa_rust.id, EmploymentStatus::Reviewing)
        .await
        .unwrap();
    assert_eq!(
        chosen(f.recruiter.evaluate(request(&f.qa, 5)).await.unwrap()),
        weaker.id
    );

    // With nobody suitable left, the full company is the answer.
    f.h.org
        .change_status(weaker.id, EmploymentStatus::OnBreak)
        .await
        .unwrap();
    let (code, _) = denial_of(f.recruiter.evaluate(request(&f.qa, 5)).await.unwrap());
    assert_eq!(code, DenialCode::CompanyAtCapacity);
}
