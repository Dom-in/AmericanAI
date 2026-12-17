use crate::common::{Harness, emp};
use aai_comms::{
    Blocker, CommsService, HandoverNotice, MessageKind, MessagePayload, Page, Participant,
    ProgressUpdate, estimate_tokens,
};
use aai_core::id::TaskId;

#[tokio::test]
async fn task_comments_are_persistent_and_ordered() {
    let h = Harness::new().await;
    let (_, worker) = emp();
    let (_, reviewer) = emp();
    let task = TaskId::new();
    let other_task = TaskId::new();

    assert!(h.comms.task_discussion(task).await.unwrap().is_empty());
    let c1 = h
        .comms
        .comment_on_task(task, worker, "Starting on the parser", MessagePayload::Chat)
        .await
        .unwrap();
    h.comms
        .comment_on_task(other_task, worker, "unrelated", MessagePayload::Chat)
        .await
        .unwrap();
    let c2 = h
        .comms
        .comment_on_task(
            task,
            worker,
            "Half way",
            MessagePayload::ProgressUpdate(ProgressUpdate {
                task: Some(task),
                percent_complete: Some(50),
                summary: "Lexer done".into(),
                next_steps: vec![],
            }),
        )
        .await
        .unwrap();
    let c3 = h
        .comms
        .comment_on_task(
            task,
            Participant::Owner,
            "Please keep error messages friendly",
            MessagePayload::Chat,
        )
        .await
        .unwrap();
    // A different employee can join the discussion without being added first.
    let c4 = h
        .comms
        .comment_on_task(
            task,
            reviewer,
            "I'll review when ready",
            MessagePayload::Chat,
        )
        .await
        .unwrap();

    let discussion = h.comms.task_discussion(task).await.unwrap();
    assert_eq!(
        discussion.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![c1.id, c2.id, c3.id, c4.id]
    );
    assert!(discussion.iter().all(|m| m.references.tasks == vec![task]));
    assert_eq!(discussion[1].kind, MessageKind::ProgressUpdate);

    let channel = h.comms.find_task_channel(task).await.unwrap().unwrap();
    assert!(h.comms.is_member(channel.id, worker).await.unwrap());
    assert!(h.comms.is_member(channel.id, reviewer).await.unwrap());

    let page = h
        .comms
        .task_discussion_page(task, Page::latest(2))
        .await
        .unwrap();
    assert_eq!(
        page.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![c3.id, c4.id]
    );
    assert!(page.has_more);
    assert!(
        h.comms
            .task_discussion_page(TaskId::new(), Page::default())
            .await
            .unwrap()
            .messages
            .is_empty()
    );
}

#[tokio::test]
async fn a_replacement_model_reads_the_discussion_after_a_switch() {
    let h = Harness::new().await;
    let (worker_id, worker) = emp();
    let task = TaskId::new();
    h.comms
        .comment_on_task(
            task,
            worker,
            "Decided to use a recursive descent parser",
            MessagePayload::Chat,
        )
        .await
        .unwrap();
    h.comms
        .comment_on_task(
            task,
            Participant::System,
            "",
            MessagePayload::HandoverNotice(HandoverNotice {
                run_id: "run-7".into(),
                from_model: "alpha".into(),
                to_model: "beta".into(),
                reason: "usage limit".into(),
                task: Some(task),
            }),
        )
        .await
        .unwrap();

    // The replacement uses a brand-new service instance over the same database:
    // nothing about the discussion lives in memory.
    let fresh = CommsService::new(h.db.clone(), h.bus.clone(), h.dir.clone());
    let discussion = fresh.task_discussion(task).await.unwrap();
    assert_eq!(discussion.len(), 2);
    assert_eq!(
        discussion[0].body,
        "Decided to use a recursive descent parser"
    );
    assert_eq!(discussion[0].author, Participant::Employee(worker_id));
    assert_eq!(discussion[1].kind, MessageKind::HandoverNotice);

    let digest = fresh.task_discussion_digest(task, 500).await.unwrap();
    assert!(digest.text.contains("recursive descent parser"));
    assert!(
        digest
            .text
            .contains("model switched alpha -> beta (run run-7): usage limit")
    );
}

#[tokio::test]
async fn digest_is_chronological_named_and_complete_when_it_fits() {
    let h = Harness::new().await;
    let (ada_id, ada) = emp();
    let (anon_id, anon) = emp();
    h.dir.name(ada_id, "Ada");
    let task = TaskId::new();

    h.comms
        .comment_on_task(
            task,
            ada,
            "Starting\n\n  on   the parser",
            MessagePayload::Chat,
        )
        .await
        .unwrap();
    h.clock.advance_secs(120);
    h.comms
        .comment_on_task(
            task,
            anon,
            "Cannot reach the staging database",
            MessagePayload::Blocker(Blocker {
                task: Some(task),
                description: "Staging DB down".into(),
                needs: Some("VPN access".into()),
            }),
        )
        .await
        .unwrap();
    h.clock.advance_secs(60);
    h.comms
        .comment_on_task(
            task,
            Participant::Owner,
            "VPN access granted",
            MessagePayload::Chat,
        )
        .await
        .unwrap();

    let digest = h.comms.task_discussion_digest(task, 1000).await.unwrap();
    let lines: Vec<&str> = digest.text.lines().collect();
    assert_eq!(lines[0], "Task discussion (3 messages, oldest first):");
    assert_eq!(
        lines[1], "[03-10 12:00] Ada (chat): Starting on the parser",
        "whitespace is collapsed to keep it compact"
    );
    let short_id = &anon_id.to_string()[..8];
    assert_eq!(
        lines[2],
        format!(
            "[03-10 12:02] employee:{short_id} (blocker): Staging DB down; needs: VPN access -- Cannot reach the staging database"
        )
    );
    assert_eq!(lines[3], "[03-10 12:03] Owner (chat): VPN access granted");
    assert_eq!(
        (digest.total_messages, digest.included, digest.omitted),
        (3, 3, 0)
    );
    assert_eq!(digest.estimated_tokens, estimate_tokens(&digest.text));
}

#[tokio::test]
async fn digest_respects_the_budget_keeping_the_most_recent() {
    let h = Harness::new().await;
    let (_, worker) = emp();
    let task = TaskId::new();
    for i in 1..=60 {
        h.comms
            .comment_on_task(
                task,
                worker,
                &format!("Progress note number {i} with some explanatory detail"),
                MessagePayload::Chat,
            )
            .await
            .unwrap();
    }
    h.comms
        .delete_message(h.comms.task_discussion(task).await.unwrap()[59].id, worker)
        .await
        .unwrap();

    let full = h.comms.task_discussion_digest(task, 100_000).await.unwrap();
    assert_eq!(
        (full.total_messages, full.included, full.omitted),
        (59, 59, 0),
        "deleted comments are not part of the digest"
    );

    for budget in [150usize, 400, 1000] {
        let digest = h.comms.task_discussion_digest(task, budget).await.unwrap();
        assert!(
            digest.estimated_tokens <= budget,
            "budget {budget}: {} tokens",
            digest.estimated_tokens
        );
        assert!(estimate_tokens(&digest.text) <= budget);
        assert!(digest.included > 0 && digest.omitted > 0, "budget {budget}");
        assert_eq!(digest.included + digest.omitted, 59);
        let lines: Vec<&str> = digest.text.lines().collect();
        assert!(
            lines[0].contains(&format!("{} earlier omitted", digest.omitted)),
            "{}",
            lines[0]
        );
        assert!(
            lines.last().unwrap().contains("number 59 "),
            "the newest comment is always kept"
        );
        let first_kept = 59 - digest.included + 1;
        assert!(
            lines[1].contains(&format!("number {first_kept} ")),
            "kept comments are the contiguous newest ones, oldest first"
        );
        assert_eq!(lines.len() as u64, digest.included + 1);
    }

    // Larger budgets never include fewer messages.
    let small = h
        .comms
        .task_discussion_digest(task, 150)
        .await
        .unwrap()
        .included;
    let large = h
        .comms
        .task_discussion_digest(task, 1000)
        .await
        .unwrap()
        .included;
    assert!(large > small);

    // Degenerate budgets produce nothing rather than overflowing.
    let none = h.comms.task_discussion_digest(task, 3).await.unwrap();
    assert!(none.text.is_empty());
    assert_eq!(
        (none.included, none.omitted, none.estimated_tokens),
        (0, 59, 0)
    );
    let no_task = h
        .comms
        .task_discussion_digest(TaskId::new(), 100)
        .await
        .unwrap();
    assert!(no_task.text.is_empty() && no_task.total_messages == 0);
}
