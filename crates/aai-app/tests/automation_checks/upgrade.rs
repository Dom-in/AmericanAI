use crate::world::*;
use aai_automation::RunStatus;
use aai_browser::BrowserConfig;
use aai_storage::Db;

/// A database from before this version: the same automation goes on exactly
/// as before, without looking first and with the employee's usual model.
#[tokio::test]
async fn an_automation_from_before_the_update_works_unchanged() {
    let mut w = world().await;
    let file = w.dir.path().join("app.db");
    w.db = Db::open(&file).await.unwrap();
    w.core = assemble(&w.db, w.dir.path(), &w.clock, BrowserConfig::default()).await;
    let authority = w.core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    w.owner = authority.start_unlocked_session().await.unwrap().0.actor();
    w.company = w
        .core
        .admin_create_company(&w.owner, aai_org::NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = w.hire(&["web.fetch"]).await;
    let id = w.create(&w.draft(ada, None)).await.unwrap();
    w.hour().await;
    assert_eq!(w.tasks().await.len(), 1);

    // Back to how the database was before the update.
    for sql in [
        "DROP TABLE automation_check_snapshots",
        "DROP TABLE automation_models",
        "DELETE FROM _sqlx_migrations WHERE version = 133",
    ] {
        sqlx::query(sql).execute(w.db.pool()).await.unwrap();
    }
    let before = w.view_definition(id).await;
    w.db.pool().close().await;

    w.db = Db::open(&file).await.unwrap();
    w.core = assemble(&w.db, w.dir.path(), &w.clock, BrowserConfig::default()).await;
    w.core.automation.recover().await.unwrap();
    assert_eq!(w.view_definition(id).await, before);
    let v = w.view(id).await;
    assert!(v.workflow.spec.enabled && v.check.is_none() && v.model.is_none());
    assert!(v.can_check && v.can_choose_model, "both can be chosen now");
    w.hour().await;
    let runs = w.runs(id).await;
    assert_eq!(runs.len(), 2);
    assert!(
        runs.iter()
            .all(|r| r.run.status == RunStatus::Succeeded && r.check.is_none())
    );
    assert_eq!(w.tasks().await.len(), 2);
}

impl World {
    async fn view_definition(&self, id: aai_automation::WorkflowId) -> String {
        use sqlx::Row;
        let row = sqlx::query("SELECT * FROM automation_workflows WHERE id = ?")
            .bind(id.to_string())
            .fetch_one(self.db.pool())
            .await
            .unwrap();
        (0..row.len())
            .map(|i| row.try_get::<String, _>(i).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("|")
    }
}
