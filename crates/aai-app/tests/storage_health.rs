//! Storage health (aai-app `storage_health`): the report from real
//! measurements, retention rules that delete only on the owner's click and
//! are audited, and compaction that waits for idle work.

use aai_app::AppCore;
use aai_app::storage_health::RetentionSettings;
use aai_core::CoreError;
use aai_gateway::{MemorySecretStore, SecretStore};
use aai_security::{Actor, AuditQuery};
use aai_storage::maintenance::RetentionKind;
use aai_storage::{sqlx, ts};
use chrono::{Duration, Utc};
use std::sync::Arc;

async fn owner(core: &AppCore) -> Actor {
    let authority = core.security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    authority.start_unlocked_session().await.unwrap().0.actor()
}

async fn finished_run(core: &AppCore, id: &str, days_ago: i64, messages: usize) {
    let pool = core.db.pool();
    let finished = ts(Utc::now() - Duration::days(days_ago));
    sqlx::query(
        "INSERT INTO agent_runs (id, employee_id, status, objective, state, created_at, updated_at, finished_at)
         VALUES (?, 'e', 'completed', 'o', '{}', ?, ?, ?)",
    )
    .bind(id)
    .bind(&finished)
    .bind(&finished)
    .bind(&finished)
    .execute(pool)
    .await
    .unwrap();
    for seq in 0..messages {
        sqlx::query("INSERT INTO run_messages (run_id, seq, message, at) VALUES (?, ?, 'm', ?)")
            .bind(id)
            .bind(seq as i64)
            .bind(&finished)
            .execute(pool)
            .await
            .unwrap();
    }
}

async fn audited(core: &AppCore, change: &str) -> usize {
    let q = AuditQuery {
        action: Some("settings.change".into()),
        ..Default::default()
    };
    core.security
        .audit()
        .query(&q)
        .await
        .unwrap()
        .entries
        .iter()
        .filter(|e| e.details["change"] == change)
        .count()
}

#[tokio::test]
async fn growth_is_not_known_until_there_are_two_measurements() {
    let core = AppCore::open_in_memory().await.unwrap();
    let r = core.storage_report().await.unwrap();
    assert_eq!(r.samples.len(), 1);
    assert!(r.growth.is_none());
    assert!(
        r.data_folder.is_none(),
        "an in-memory database has no folder"
    );
    let db = r.database.expect("the database size is read");
    assert!(db.bytes > 0);
    assert!(!db.largest_tables.is_empty());
    assert!(r.compact_blockers.is_empty());
    assert_eq!(r.retention, RetentionSettings::default());
    assert!(
        r.retention_previews
            .iter()
            .all(|p| p.would_remove.is_none()),
        "kept forever by default"
    );
    // Reading again within the hour does not add a measurement.
    let again = core.storage_report().await.unwrap();
    assert_eq!(again.samples.len(), 1);
    assert!(again.growth.is_none());
}

#[tokio::test]
async fn a_data_folder_on_disk_is_measured() {
    let dir = tempfile::tempdir().unwrap();
    let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::default());
    let core = AppCore::open_with_secrets(dir.path(), secrets)
        .await
        .unwrap();
    let r = core.storage_report().await.unwrap();
    let folder = r.data_folder.expect("measured");
    assert!(folder.total.bytes > 0);
    assert!(
        folder
            .parts
            .iter()
            .any(|p| p.name == "database" && p.size.bytes > 0)
    );
    assert_eq!(r.samples[0].data_bytes, Some(folder.total.bytes));
    core.db.close().await;
}

#[tokio::test]
async fn retention_deletes_only_on_the_owners_click_and_is_audited() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    finished_run(&core, "old", 120, 4).await;
    finished_run(&core, "recent", 3, 2).await;

    // Employees cannot change or apply a rule; odd ages are refused.
    let employee = Actor::Employee(aai_core::id::EmployeeId::new());
    let rule = RetentionSettings {
        transcripts_days: Some(90),
        ..Default::default()
    };
    assert!(matches!(
        core.storage_set_retention(&employee, rule).await,
        Err(CoreError::PermissionDenied(_))
    ));
    assert!(
        core.storage_set_retention(
            &owner,
            RetentionSettings {
                transcripts_days: Some(7),
                ..Default::default()
            }
        )
        .await
        .is_err()
    );
    // Nothing to apply while everything is kept.
    assert!(
        core.storage_apply_retention(&owner, RetentionKind::Transcripts)
            .await
            .is_err()
    );

    // Saving a rule deletes nothing; the report shows what it would remove.
    core.storage_set_retention(&owner, rule).await.unwrap();
    let r = core.storage_report().await.unwrap();
    let preview = r
        .retention_previews
        .iter()
        .find(|p| p.kind == RetentionKind::Transcripts)
        .unwrap();
    assert_eq!(preview.would_remove.map(|c| (c.rows, c.runs)), Some((4, 1)));
    let count = |core: &AppCore| {
        let pool = core.db.pool().clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM run_messages")
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(count(&core).await, 6);

    assert!(matches!(
        core.storage_apply_retention(&employee, RetentionKind::Transcripts)
            .await,
        Err(CoreError::PermissionDenied(_))
    ));
    let removed = core
        .storage_apply_retention(&owner, RetentionKind::Transcripts)
        .await
        .unwrap();
    assert_eq!((removed.rows, removed.runs), (4, 1));
    assert_eq!(count(&core).await, 2);
    assert_eq!(audited(&core, "storage.retention.delete").await, 1);
}

#[tokio::test]
async fn compacting_needs_a_person_and_is_audited() {
    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let employee = Actor::Employee(aai_core::id::EmployeeId::new());
    assert!(matches!(
        core.storage_compact(&employee).await,
        Err(CoreError::PermissionDenied(_))
    ));
    let out = core.storage_compact(&owner).await.unwrap();
    assert!(out.bytes_after > 0);
    assert_eq!(audited(&core, "storage.compact").await, 1);
}

/// A provider that waits before answering, so a run stays under way a while.
struct Slow(aai_gateway::MockProvider);

#[async_trait::async_trait]
impl aai_gateway::ModelProvider for Slow {
    async fn list_models(&self) -> aai_gateway::ProviderResult<Vec<aai_gateway::ModelInfo>> {
        self.0.list_models().await
    }
    async fn chat(
        &self,
        req: &aai_gateway::ChatRequest,
    ) -> aai_gateway::ProviderResult<aai_gateway::ChatResponse> {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        self.0.chat(req).await
    }
    async fn chat_stream(
        &self,
        req: &aai_gateway::ChatRequest,
    ) -> aai_gateway::ProviderResult<aai_gateway::EventStream> {
        self.0.chat_stream(req).await
    }
}

#[tokio::test]
async fn compacting_is_refused_with_the_reason_while_work_runs() {
    use aai_gateway::{MockProvider, MockStep, NewAccount, ProviderKind};
    use aai_org::{NewCompany, NewEmployee, RoleKind};
    use aai_tasks::{NewTask, TaskStatus};

    let core = AppCore::open_in_memory().await.unwrap();
    let owner = owner(&core).await;
    let mock = MockProvider::new(&["m"]);
    mock.push(MockStep::Text("Done.".into()));
    let acc = core
        .gateway
        .add_account(NewAccount {
            provider: ProviderKind::Mock,
            display_name: "Main".into(),
            base_url: None,
            api_key: None,
            account_group: None,
            priority: Some(1),
            monthly_limit_usd: None,
        })
        .await
        .unwrap();
    core.gateway.install_provider(acc.id, Arc::new(Slow(mock)));
    core.gateway.discover_models(acc.id).await.unwrap();
    let company = core
        .org
        .create_company(NewCompany::named("Studio"))
        .await
        .unwrap()
        .id;
    let ada = core
        .org
        .hire_employee(NewEmployee::new(
            company,
            "Ada",
            "Developer",
            RoleKind::Specialist,
        ))
        .await
        .unwrap()
        .id;
    let mut new = NewTask::new(company, "Write it up");
    new.status = Some(TaskStatus::Ready);
    let task = core.owner_tasks().create_task(new).await.unwrap();
    core.owner_tasks().assign(task.id, ada).await.unwrap();
    core.start_task_work(task.id).await.unwrap();

    let r = core.storage_report().await.unwrap();
    assert_eq!(r.compact_blockers.len(), 1, "{:?}", r.compact_blockers);
    let refused = core.storage_compact(&owner).await.unwrap_err();
    assert!(
        matches!(&refused, CoreError::Conflict(m) if m.contains("being worked on")),
        "{refused}"
    );
    assert_eq!(audited(&core, "storage.compact").await, 0);

    assert!(core.wait_for_idle(std::time::Duration::from_secs(20)).await);
    core.storage_compact(&owner).await.unwrap();
}
