//! Escalation to managers and owners.

use super::*;

#[tokio::test]
async fn escalation_goes_to_the_manager_in_the_task_discussion() {
    let h = Harness::new().await;
    let (worker_id, worker) = emp();
    let (manager_id, manager) = emp();
    h.dir.set_manager(worker_id, manager_id);
    let task = TaskId::new();
    let mut events = h.bus.subscribe();

    let msg = h
        .comms
        .escalate(
            worker_id,
            "  The vendor API has been down for a day  ",
            Some(task),
        )
        .await
        .unwrap();

    assert_eq!(msg.kind, MessageKind::Escalation);
    assert_eq!(msg.author, worker);
    assert_eq!(msg.body, "The vendor API has been down for a day");
    assert_eq!(
        msg.payload,
        MessagePayload::Escalation(Escalation {
            from: worker_id,
            to: manager,
            reason: "The vendor API has been down for a day".into(),
            task: Some(task)
        })
    );
    assert_eq!(msg.references.tasks, vec![task]);
    let channel = h.comms.channel(msg.channel_id).await.unwrap();
    assert_eq!(
        channel.kind,
        ChannelKind::Task(task),
        "the escalation stays with the task"
    );
    assert_eq!(h.comms.task_discussion(task).await.unwrap().len(), 1);

    let inbox = h
        .comms
        .inbox(manager, &InboxFilter::default())
        .await
        .unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(
        (inbox[0].reason, inbox[0].message_id),
        (InboxReason::Escalation, msg.id)
    );
    assert_eq!(h.comms.inbox_count(Participant::Owner).await.unwrap(), 0);
    // The manager can read and answer in the discussion.
    h.comms
        .comment_on_task(
            task,
            manager,
            "Switch to the fallback vendor",
            MessagePayload::Chat,
        )
        .await
        .unwrap();

    let event = events.recv().await.unwrap();
    assert_eq!(event.kind, EventKind::AgentRequestedHelp);
    assert_eq!(event.payload["employee_id"], serde_json::json!(worker_id));
    assert_eq!(
        event.payload["to_employee_id"],
        serde_json::json!(manager_id)
    );
    assert_eq!(event.payload["task_id"], serde_json::json!(task));
    assert_eq!(event.payload["message_id"], serde_json::json!(msg.id));
}

#[tokio::test]
async fn escalation_without_a_manager_goes_to_the_owner() {
    let h = Harness::new().await;
    let (ceo_id, ceo) = emp();
    let mut events = h.bus.subscribe();

    let msg = h
        .comms
        .escalate(ceo_id, "We are out of budget", None)
        .await
        .unwrap();
    assert_eq!(
        msg.payload,
        MessagePayload::Escalation(Escalation {
            from: ceo_id,
            to: Participant::Owner,
            reason: "We are out of budget".into(),
            task: None
        })
    );
    // Without a task it goes to the direct channel between the two.
    let channel = h.comms.channel(msg.channel_id).await.unwrap();
    assert_eq!(channel.kind, ChannelKind::Direct);
    assert_eq!(
        channel.id,
        h.comms
            .direct_channel(Participant::Owner, ceo)
            .await
            .unwrap()
            .id
    );

    let inbox = h
        .comms
        .inbox(Participant::Owner, &InboxFilter::default())
        .await
        .unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(
        inbox[0].reason,
        InboxReason::Escalation,
        "an escalation outranks the direct-message reason"
    );
    assert_eq!(events.recv().await.unwrap().payload["to"], "owner");
}

#[tokio::test]
async fn escalation_chain_and_edge_cases() {
    let h = Harness::new().await;
    let (worker_id, _) = emp();
    let (manager_id, manager) = emp();
    let (director_id, director) = emp();
    h.dir.set_manager(worker_id, manager_id);
    h.dir.set_manager(manager_id, director_id);
    // A directory that says someone manages themselves must not create a loop.
    h.dir.set_manager(director_id, director_id);

    h.comms
        .escalate(worker_id, "level one", None)
        .await
        .unwrap();
    h.comms
        .escalate(manager_id, "level two", None)
        .await
        .unwrap();
    let top = h
        .comms
        .escalate(director_id, "level three", None)
        .await
        .unwrap();

    assert_eq!(h.comms.inbox_count(manager).await.unwrap(), 1);
    assert_eq!(h.comms.inbox_count(director).await.unwrap(), 1);
    assert_eq!(h.comms.inbox_count(Participant::Owner).await.unwrap(), 1);
    assert!(matches!(
        top.payload,
        MessagePayload::Escalation(Escalation {
            to: Participant::Owner,
            ..
        })
    ));

    assert!(matches!(
        h.comms.escalate(worker_id, "   ", None).await,
        Err(CommsError::Invalid(_))
    ));
}
