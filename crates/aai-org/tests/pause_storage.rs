//! Pause storage: cleanup with the org, persistence across restarts, and the
//! query plan of the worker's check.

mod common;

use aai_org::{CompanyPolicy, PauseScope, RoleKind};
use common::{Harness, human_owner};

struct Small {
    company: aai_core::id::CompanyId,
    leaf: aai_core::id::EmployeeId,
}

/// Engineering > Backend with one employee in Backend.
async fn small(h: &Harness) -> Small {
    let c = h.company("Acme", CompanyPolicy::default()).await;
    let eng = h.department(c.id, "Engineering").await;
    let backend = h.sub_department(c.id, eng.id, "Backend").await;
    let ceo = h.hire(c.id, "Ada", RoleKind::Ceo, None, None).await;
    let leaf = h
        .hire(
            c.id,
            "Bo",
            RoleKind::Specialist,
            Some(backend.id),
            Some(ceo.id),
        )
        .await;
    Small {
        company: c.id,
        leaf: leaf.id,
    }
}

#[tokio::test]
async fn deleting_a_department_or_company_removes_its_pauses() {
    let h = Harness::new().await;
    let f = small(&h).await;
    let owner = human_owner().await;
    let empty = h.department(f.company, "Empty").await;
    h.org
        .pause(PauseScope::Department(empty.id), "x", &owner)
        .await
        .unwrap();
    h.org
        .pause(PauseScope::Company(f.company), "y", &owner)
        .await
        .unwrap();
    h.org.delete_department(empty.id).await.unwrap();
    let left = h.org.active_pauses(f.company).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].scope, PauseScope::Company(f.company));

    h.org.delete_company(f.company).await.unwrap();
    let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM org_pauses")
        .fetch_one(h.db.pool())
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn a_pause_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("org.db");
    let owner = human_owner().await;
    let (employee, pause_id) = {
        let db = aai_storage::Db::open(&path).await.unwrap();
        let org = aai_org::OrgService::new(db.clone(), aai_core::EventBus::new(16));
        let c = org
            .create_company(aai_org::NewCompany::named("Keep"))
            .await
            .unwrap();
        let e = org
            .hire_employee(common::new_employee(c.id, "Fay", RoleKind::Ceo, None, None))
            .await
            .unwrap();
        let p = org
            .pause(PauseScope::Company(c.id), "overnight", &owner)
            .await
            .unwrap();
        db.close().await;
        (e.id, p.id)
    };
    let db = aai_storage::Db::open(&path).await.unwrap();
    let org = aai_org::OrgService::new(db.clone(), aai_core::EventBus::new(16));
    let why = org
        .is_paused(employee)
        .await
        .unwrap()
        .expect("still paused");
    assert_eq!(why.pause_id, pause_id);
    assert_eq!(why.reason, "overnight");
    db.close().await;
}

#[tokio::test]
async fn is_paused_is_one_indexed_lookup() {
    let h = Harness::new().await;
    let f = small(&h).await;
    let sql = format!("EXPLAIN QUERY PLAN {}", aai_org::pause::IS_PAUSED_SQL);
    let rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(f.leaf.to_string())
        .fetch_all(h.db.pool())
        .await
        .unwrap();
    let plan: Vec<&str> = rows.iter().map(|r| r.3.as_str()).collect();
    let text = plan.join("\n");
    assert!(text.contains("idx_org_pauses_active"), "{text}");
    for line in &plan {
        let scans_table =
            |t: &str| line.starts_with(&format!("SCAN {t}")) && !line.contains("USING");
        assert!(
            !scans_table("org_pauses") && !scans_table("employees") && !scans_table("p"),
            "full scan in plan:\n{text}"
        );
    }
}
