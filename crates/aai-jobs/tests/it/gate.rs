use crate::common::human_owner;
use aai_core::id::{CompanyId, TaskId};
use aai_jobs::{AnalysisPurpose, AuthorisationGate, JobsError};
use aai_storage::Db;

fn files(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

const WHY: &str = "Our own legacy tool; we need its file format for the new version.";

#[tokio::test]
async fn tool_calls_are_refused_without_an_owner_record() {
    let gate = AuthorisationGate::new(&Db::open_in_memory().await.unwrap());
    let owner = human_owner().await;
    let (company, task) = (CompanyId::new(), TaskId::new());

    // No task, no record: refused.
    let err = gate.check_target(company, None, "a.bin").await.unwrap_err();
    assert!(matches!(err, JobsError::PermissionDenied(_)), "{err}");
    let err = gate
        .check_target(company, Some(task), "a.bin")
        .await
        .unwrap_err();
    assert!(matches!(err, JobsError::PermissionDenied(_)), "{err}");

    // An employee or the system cannot record one.
    for actor in [
        aai_security::Actor::System,
        aai_security::Actor::Employee(aai_core::id::EmployeeId::new()),
    ] {
        let err = gate
            .record(
                &actor,
                company,
                task,
                AnalysisPurpose::Interoperability,
                WHY,
                &files(&["a.bin"]),
                true,
            )
            .await
            .unwrap_err();
        assert!(matches!(err, JobsError::PermissionDenied(_)), "{err}");
    }
    assert!(gate.get(task).await.unwrap().is_none());

    // The owner records it: listed files and folders pass, others do not.
    gate.record(
        &owner,
        company,
        task,
        AnalysisPurpose::Interoperability,
        WHY,
        &files(&["inbox/a.bin", "samples/"]),
        true,
    )
    .await
    .unwrap();
    gate.check_target(company, Some(task), "inbox/a.bin")
        .await
        .unwrap();
    gate.check_target(company, Some(task), "./inbox\\a.bin")
        .await
        .unwrap();
    gate.check_target(company, Some(task), "samples/x/y.dll")
        .await
        .unwrap();
    for bad in [
        "inbox/b.bin",
        "samples/../secret.key",
        "/etc/passwd",
        "C:/x.dll",
    ] {
        let err = gate
            .check_target(company, Some(task), bad)
            .await
            .unwrap_err();
        assert!(
            matches!(err, JobsError::PermissionDenied(_)),
            "{bad}: {err}"
        );
    }
    // Another company's run cannot use it.
    let err = gate
        .check_target(CompanyId::new(), Some(task), "inbox/a.bin")
        .await
        .unwrap_err();
    assert!(matches!(err, JobsError::PermissionDenied(_)), "{err}");

    // Revoked: refused again.
    assert!(gate.revoke(&owner, company, task).await.unwrap());
    assert!(
        gate.check_target(company, Some(task), "inbox/a.bin")
            .await
            .is_err()
    );
    assert!(!gate.revoke(&owner, company, task).await.unwrap());
}

#[tokio::test]
async fn a_refused_statement_is_not_stored() {
    let gate = AuthorisationGate::new(&Db::open_in_memory().await.unwrap());
    let owner = human_owner().await;
    let (company, task) = (CompanyId::new(), TaskId::new());
    let err = gate
        .record(
            &owner,
            company,
            task,
            AnalysisPurpose::Compatibility,
            "Bypass the licence check of this program",
            &files(&["a.exe"]),
            true,
        )
        .await
        .unwrap_err();
    assert!(matches!(err, JobsError::Invalid(_)), "{err}");
    assert!(gate.get(task).await.unwrap().is_none());
}
