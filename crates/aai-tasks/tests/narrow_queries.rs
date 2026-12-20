//! Reads that used to load a whole company and now ask SQL for less.

mod common;

use aai_core::id::{EmployeeId, TaskId};
use aai_tasks::repo::TaskRepo;
use aai_tasks::{Task, TaskCursor, TaskFilter, TaskNode, TaskStatus};
use common::Fx;
use std::collections::HashMap;

fn ids(tasks: &[Task]) -> Vec<TaskId> {
    tasks.iter().map(|t| t.id).collect()
}

#[tokio::test]
async fn paging_walks_the_same_list_in_order() {
    let fx = Fx::new().await;
    for i in 0..7 {
        fx.task(&format!("Task {i}")).await;
    }
    // Another company's tasks never leak in.
    let other = fx.add_company("Other").await;
    fx.svc
        .create_task(aai_tasks::NewTask::new(other, "Elsewhere"))
        .await
        .unwrap();
    let filter = TaskFilter::company(fx.company);
    let all = fx.svc.list_tasks(&filter).await.unwrap();
    assert_eq!(all.len(), 7);

    let mut paged = Vec::new();
    let mut after = None;
    loop {
        let page = fx.svc.list_tasks_page(&filter, after, 3).await.unwrap();
        paged.extend(page.iter().cloned());
        if page.len() < 3 {
            break;
        }
        after = page.last().map(TaskCursor::after);
    }
    assert_eq!(ids(&paged), ids(&all));
    // A zero limit still returns a page rather than nothing.
    assert_eq!(
        fx.svc
            .list_tasks_page(&filter, None, 0)
            .await
            .unwrap()
            .len(),
        1
    );
}

fn tree_ids(node: &TaskNode) -> Vec<(TaskId, Vec<TaskId>)> {
    let mut out = vec![(
        node.task.id,
        node.children.iter().map(|c| c.task.id).collect(),
    )];
    for c in &node.children {
        out.extend(tree_ids(c));
    }
    out
}

#[tokio::test]
async fn subtask_tree_and_progress_read_only_the_descendants() {
    let fx = Fx::new().await;
    let root = fx.task("Root").await;
    let sibling = fx.task("Unrelated").await;
    let child = |title: &str, parent: TaskId| {
        let mut new = fx.new_task(title);
        new.parent = Some(parent);
        new
    };
    let a = fx.svc.create_task(child("A", root.id)).await.unwrap();
    let b = fx.svc.create_task(child("B", root.id)).await.unwrap();
    let a1 = fx.svc.create_task(child("A1", a.id)).await.unwrap();
    let a2 = fx.svc.create_task(child("A2", a.id)).await.unwrap();
    let a1x = fx.svc.create_task(child("A1x", a1.id)).await.unwrap();
    fx.svc
        .create_task(child("Elsewhere", sibling.id))
        .await
        .unwrap();

    let tree = fx.svc.subtask_tree(root.id).await.unwrap();
    assert_eq!(
        tree_ids(&tree),
        vec![
            (root.id, vec![a.id, b.id]),
            (a.id, vec![a1.id, a2.id]),
            (a1.id, vec![a1x.id]),
            (a1x.id, vec![]),
            (a2.id, vec![]),
            (b.id, vec![]),
        ]
    );
    let leaf = fx.svc.subtask_tree(b.id).await.unwrap();
    assert!(leaf.children.is_empty());

    // Progress over the tree: one of the two live children of A done.
    let who = fx.add_employee("Ada").await;
    fx.finish(a2.id, who).await;
    let progress = fx.svc.task_progress(a.id).await.unwrap();
    assert_eq!((progress.done, progress.total), (1, 2));
    let root_progress = fx.svc.task_progress(root.id).await.unwrap();
    assert_eq!(root_progress.total, 2);
}

#[tokio::test]
async fn active_workload_counts_what_the_scheduler_counted() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let bob = fx.add_employee("Bob").await;
    let t1 = fx.task("One").await;
    let t2 = fx.task("Two").await;
    let t3 = fx.task("Three").await;
    let t4 = fx.task("Four").await;
    fx.start(t1.id, ada).await;
    fx.start(t2.id, ada).await;
    fx.go(t3.id, TaskStatus::Ready).await;
    fx.svc.assign(t3.id, bob).await.unwrap();
    fx.finish(t4.id, bob).await; // completed: not active

    let repo = TaskRepo::new(fx.db.pool().clone());
    let counted: HashMap<EmployeeId, u32> = repo
        .active_workload(fx.company)
        .await
        .unwrap()
        .into_iter()
        .collect();
    // The old way: load everything and count in Rust.
    let mut expected: HashMap<EmployeeId, u32> = HashMap::new();
    for t in fx
        .svc
        .list_tasks(&TaskFilter::company(fx.company))
        .await
        .unwrap()
    {
        if t.status.is_active()
            && let Some(e) = t.assignee
        {
            *expected.entry(e).or_default() += 1;
        }
    }
    assert_eq!(counted, expected);
    assert_eq!(counted.get(&ada), Some(&2));
    assert_eq!(counted.get(&bob), Some(&1));
}

#[tokio::test]
async fn counts_titles_and_completions_match_the_full_list() {
    let fx = Fx::new().await;
    let ada = fx.add_employee("Ada").await;
    let open = fx.task("Open").await;
    let running = fx.task("Running").await;
    let first = fx.task("Done first").await;
    let second = fx.task("Done second").await;
    fx.start(running.id, ada).await;
    let before = aai_core::now();
    fx.finish(first.id, ada).await;
    fx.finish(second.id, ada).await;
    let other = fx.add_company("Other").await;
    let elsewhere = fx
        .svc
        .create_task(aai_tasks::NewTask::new(other, "Elsewhere"))
        .await
        .unwrap();

    let mut expected: HashMap<TaskStatus, usize> = HashMap::new();
    for t in fx.svc.list_tasks(&TaskFilter::default()).await.unwrap() {
        *expected.entry(t.status).or_default() += 1;
    }
    assert_eq!(fx.svc.status_counts().await.unwrap(), expected);
    assert_eq!(expected.get(&TaskStatus::Completed), Some(&2));

    // Titles include finished tasks and stay inside the company.
    let titles: HashMap<TaskId, String> = fx
        .svc
        .task_titles(fx.company)
        .await
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(titles.len(), 4);
    assert_eq!(titles[&open.id], "Open");
    assert_eq!(titles[&first.id], "Done first");
    assert!(!titles.contains_key(&elsewhere.id));

    let done = fx.svc.completed_since(before).await.unwrap();
    assert_eq!(ids(&done), vec![second.id, first.id], "newest first");
    let later = aai_core::now() + chrono::Duration::hours(1);
    assert!(fx.svc.completed_since(later).await.unwrap().is_empty());
}

#[tokio::test]
async fn counting_by_status_reads_an_index_and_no_task_row() {
    let fx = Fx::new().await;
    let plan: Vec<(i64, i64, i64, String)> =
        sqlx::query_as("EXPLAIN QUERY PLAN SELECT status, COUNT(*) FROM tasks GROUP BY status")
            .fetch_all(fx.db.pool())
            .await
            .unwrap();
    assert!(plan[0].3.contains("COVERING INDEX"), "{}", plan[0].3);
}
