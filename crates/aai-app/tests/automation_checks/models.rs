use crate::world::*;
use aai_app::automations::{ModelState, ModelView};
use aai_automation::WorkflowId;
use aai_budget::{Limit, Period, Scope};
use aai_comms::{NotificationFilter, NotificationKind};
use aai_core::id::{EmployeeId, TaskId};
use aai_gateway::{MockProvider, MockStep, ProviderError};
use aai_tasks::{NewTask, TaskStatus};

impl World {
    /// The work of one run of this automation, without doing it.
    async fn given(&self) -> TaskId {
        let before = self.tasks().await.len();
        self.hour().await;
        let tasks = self.tasks().await;
        assert_eq!(tasks.len(), before + 1);
        tasks[before].id
    }

    async fn model(&self, id: WorkflowId) -> ModelView {
        self.view(id).await.model.expect("a model was chosen")
    }

    async fn status(&self, task: TaskId) -> TaskStatus {
        self.core.task_view(task).await.unwrap().detail.task.status
    }

    /// Titles of what the owner was told about models, oldest first.
    async fn told(&self) -> Vec<String> {
        let mut all = self
            .core
            .notifications
            .list(&NotificationFilter::default())
            .await
            .unwrap();
        all.sort_by_key(|n| n.created_at);
        all.into_iter()
            .filter(|n| n.kind == NotificationKind::AgentSwitchedProvider)
            .map(|n| n.title)
            .collect()
    }

    async fn own_work(&self, who: EmployeeId) -> TaskId {
        let mut new = NewTask::new(self.company, "Something else");
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.work(t.id).await;
        t.id
    }
}

fn calls(models: [&MockProvider; 2]) -> (usize, usize) {
    (models[0].requests().len(), models[1].requests().len())
}

/// Only what screens can do, from a fresh profile.
#[tokio::test]
async fn the_chosen_model_does_the_automations_work_and_only_that() {
    let w = world().await;
    let (usual_id, usual) = w.account("Usual", 1, Some(2.0)).await;
    w.usual(usual_id, "usual").await;
    let (other_id, other) = w.account("Other", 2, Some(1.0)).await;
    let ada = w.hire(&[]).await;
    let mut draft = w.draft(ada, None);
    draft.model = Some(pick(other_id, "other"));
    let preview = w
        .core
        .scheduled_task_preview(&w.owner, &draft)
        .await
        .unwrap();
    let priced = serde_json::to_string(&preview.cost).unwrap();
    assert!(
        priced.contains("other") && !priced.contains("usual"),
        "{priced}"
    );

    let id = w.create(&draft).await.unwrap();
    let m = w.model(id).await;
    assert_eq!(
        (m.state, m.model_name.as_str(), m.away_since),
        (ModelState::Ready, "other", None)
    );

    let task = w.given().await;
    w.work(task).await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    assert_eq!(calls([&usual, &other]), (0, 1));

    w.own_work(ada).await;
    assert_eq!(
        calls([&usual, &other]),
        (1, 1),
        "other work keeps the usual model"
    );
    assert!(w.told().await.is_empty());

    // Back to the usual model.
    w.core
        .automation_model_set(&w.owner, id, None)
        .await
        .unwrap();
    assert!(w.view(id).await.model.is_none());
    let task = w.given().await;
    w.work(task).await;
    assert_eq!(calls([&usual, &other]), (2, 1));
}

#[tokio::test]
async fn without_the_chosen_model_work_waits_rather_than_cost_more() {
    let w = world().await;
    let (usual_id, usual) = w.account("Usual", 1, Some(2.0)).await;
    w.usual(usual_id, "usual").await;
    let (_, unpriced) = w.account("Unpriced", 3, None).await;
    let (gone_id, gone) = w.account("Gone", 2, Some(1.0)).await;
    let ada = w.hire(&[]).await;
    let mut draft = w.draft(ada, None);
    draft.model = Some(pick(gone_id, "gone"));
    let id = w.create(&draft).await.unwrap();
    w.core.gateway.remove_account(gone_id).await.unwrap();
    let m = w.model(id).await;
    assert_eq!((m.state, m.away_since), (ModelState::AccountGone, None));
    assert_eq!(
        (m.account_name.as_str(), m.model_name.as_str()),
        ("Gone", "gone")
    );

    let task = w.given().await;
    w.work(task).await;
    assert_ne!(w.status(task).await, TaskStatus::Completed);
    assert_eq!(calls([&usual, &unpriced]), (0, 0));
    assert!(gone.requests().is_empty());
    let view = serde_json::to_string(&w.core.task_view(task).await.unwrap()).unwrap();
    assert!(
        view.contains("the model chosen for this automation is not available"),
        "{view}"
    );
    let m = w.model(id).await;
    assert!(m.away_since.is_some() && m.away_model.is_none(), "{m:?}");

    // Trying again tells the owner nothing new.
    w.core.resume_waiting().await.unwrap();
    w.settle().await;
    let told = w.told().await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("waits for its AI model"), "{told:?}");

    // The owner chooses again, and the waiting work goes on by itself.
    w.core.resume_waiting_if_resources_changed().await.unwrap();
    w.settle().await;
    w.core
        .automation_model_set(&w.owner, id, None)
        .await
        .unwrap();
    w.core.resume_waiting_if_resources_changed().await.unwrap();
    w.settle().await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    assert_eq!(calls([&usual, &unpriced]).0, 1);
}

#[tokio::test]
async fn a_signed_out_model_is_replaced_only_by_one_that_costs_no_more() {
    let w = world().await;
    let (dear_id, dear) = w.account("Dear", 1, Some(5.0)).await;
    w.usual(dear_id, "dear").await;
    let (_, cheap) = w.account("Cheap", 2, Some(0.5)).await;
    let (id_mid, mid) = w.account("Mid", 3, Some(1.0)).await;
    mid.push(MockStep::Fail(ProviderError::Auth("signed out".into())));
    let ada = w.hire(&[]).await;
    let mut draft = w.draft(ada, None);
    draft.model = Some(pick(id_mid, "mid"));
    let id = w.create(&draft).await.unwrap();
    let task = w.given().await;
    w.work(task).await;
    assert_eq!(w.status(task).await, TaskStatus::Completed);
    assert_eq!(
        (
            mid.requests().len(),
            cheap.requests().len(),
            dear.requests().len()
        ),
        (1, 1, 0)
    );
    let m = w.model(id).await;
    assert_eq!(m.state, ModelState::SignedOut);
    assert!(m.away_model.as_deref().unwrap().contains("Cheap"), "{m:?}");
    let told = w.told().await;
    assert!(
        told.iter()
            .any(|t| t.contains("uses another AI model for now")),
        "{told:?}"
    );

    // The employee's own work is not touched by any of this.
    w.own_work(ada).await;
    assert_eq!(dear.requests().len(), 1);
}

#[tokio::test]
async fn only_a_usable_connected_model_can_be_chosen_and_deleting_forgets_it() {
    let w = world().await;
    let (acc, _) = w.account("Main", 1, None).await;
    let ada = w.hire(&[]).await;
    let mut draft = w.draft(ada, None);
    for bad in [
        pick(acc, "no-such"),
        pick(aai_core::id::AccountId::new(), "main"),
    ] {
        draft.model = Some(bad);
        assert!(w.create(&draft).await.is_err());
    }
    draft.model = Some(pick(acc, "main"));
    draft.employee_id = None;
    assert!(w.create(&draft).await.is_err(), "nobody to work with it");
    assert!(w.core.automations_list(None).await.unwrap().is_empty());

    draft.employee_id = Some(ada);
    let id = w.create(&draft).await.unwrap();
    let system = aai_security::Actor::System;
    assert!(
        w.core
            .automation_model_set(&system, id, None)
            .await
            .is_err()
    );
    assert!(w.view(id).await.model.is_some());
    w.core.automation_delete(&w.owner, id).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM automation_models")
        .fetch_one(w.db.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

/// The company's monthly limit stops this work like any other.
#[tokio::test]
async fn a_spent_budget_stops_work_with_a_chosen_model_too() {
    let w = world().await;
    let (acc, model) = w.account("Main", 1, Some(1.0)).await;
    let ada = w.hire(&[]).await;
    let mut draft = w.draft(ada, None);
    draft.model = Some(pick(acc, "main"));
    w.create(&draft).await.unwrap();
    w.core
        .budget
        .set_cap(
            Scope::company(w.company),
            Period::Monthly,
            Limit::Tokens { tokens: 10 },
            &w.owner,
        )
        .await
        .unwrap();
    let task = w.given().await;
    let _ = w.core.start_task_work(task).await;
    w.settle().await;
    assert_ne!(w.status(task).await, TaskStatus::Completed);
    assert!(model.requests().is_empty());
}
