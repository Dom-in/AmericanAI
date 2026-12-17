use crate::{create, note, service};
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use aai_memory::text::estimate_tokens;
use aai_memory::{ContextReason, ContextRequest, Kind, MemoryError, MemoryService, Scope, Source};

struct World {
    request: ContextRequest,
    task: Scope,
    project: Scope,
    employee: Scope,
    department: Scope,
    company: Scope,
    shared: Scope,
}

fn world() -> World {
    let (e, d, c, p, t) = (
        EmployeeId::new(),
        DepartmentId::new(),
        CompanyId::new(),
        ProjectId::new(),
        TaskId::new(),
    );
    World {
        request: ContextRequest {
            employee: Some(e),
            department: Some(d),
            company: Some(c),
            project: Some(p),
            task: Some(t),
            query: "payment retry webhook".into(),
            token_budget: 2000,
        },
        task: Scope::Task(t),
        project: Scope::Project(p),
        employee: Scope::Employee(e),
        department: Scope::Department(d),
        company: Scope::Company(c),
        shared: Scope::Shared(c),
    }
}

async fn populate(svc: &MemoryService, w: &World) {
    let mut instruction = note(
        w.company,
        Kind::Instruction,
        "Never push directly to the main branch; always open a pull request.",
    );
    instruction.source = Source::user("settings/instructions");
    create(svc, instruction).await;
    create(
        svc,
        note(
            w.employee,
            Kind::Instruction,
            "Write commit messages in the imperative mood.",
        ),
    )
    .await;
    let mut t = note(
        w.task,
        Kind::Discovery,
        "The payment webhook retry handler drops events when the queue is full.",
    );
    t.source = Source::task(match w.task {
        Scope::Task(id) => id,
        _ => unreachable!(),
    });
    create(svc, t).await;
    create(
        svc,
        note(
            w.project,
            Kind::Architecture,
            "Payment webhooks are retried by the dispatcher with exponential backoff.",
        ),
    )
    .await;
    create(
        svc,
        note(
            w.employee,
            Kind::Skill,
            "When debugging webhook retry issues, replay events from the dead letter queue.",
        ),
    )
    .await;
    create(
        svc,
        note(
            w.department,
            Kind::Convention,
            "Payment code changes require a second reviewer from the payments team.",
        ),
    )
    .await;
    create(
        svc,
        note(
            w.company,
            Kind::Fact,
            "The payment provider sends each webhook at most five times before giving up on retry.",
        ),
    )
    .await;
    let mut doc = note(
        w.shared,
        Kind::Documentation,
        "Webhook retry policy for payment events is documented in the integration handbook.",
    );
    doc.source = Source::document("handbook/integrations.md").with_quote("retry policy");
    create(svc, doc).await;
    create(
        svc,
        note(
            w.project,
            Kind::Fact,
            "The office plants are watered on Fridays.",
        ),
    )
    .await;
}

#[tokio::test]
async fn context_includes_instructions_orders_by_scope_and_cites_sources() {
    let (_db, svc) = service().await;
    let w = world();
    populate(&svc, &w).await;
    // Knowledge of other people and projects must never appear.
    let stranger = Scope::Employee(EmployeeId::new());
    create(
        &svc,
        note(
            stranger,
            Kind::Skill,
            "Payment webhook retry secrets of another employee.",
        ),
    )
    .await;
    create(
        &svc,
        note(
            Scope::Project(ProjectId::new()),
            Kind::Fact,
            "Another project's payment webhook retry design.",
        ),
    )
    .await;
    create(
        &svc,
        note(
            stranger,
            Kind::Instruction,
            "An instruction addressed to somebody else entirely.",
        ),
    )
    .await;

    let pack = svc.context_for(w.request.clone()).await.unwrap();

    let allowed = [
        w.task,
        w.project,
        w.employee,
        w.department,
        w.company,
        w.shared,
    ];
    assert!(
        pack.items.iter().all(|i| allowed.contains(&i.memory.scope)),
        "context leaked from another scope"
    );
    assert!(!pack.prompt.contains("another employee") && !pack.prompt.contains("somebody else"));

    // Instructions come first, closest scope first, regardless of the query.
    let instructions: Vec<_> = pack
        .items
        .iter()
        .filter(|i| i.reason == ContextReason::Instruction)
        .collect();
    assert_eq!(instructions.len(), 2);
    assert_eq!(pack.items[0].memory.scope, w.employee);
    assert_eq!(pack.items[1].memory.scope, w.company);
    assert!(
        pack.items[2..]
            .iter()
            .all(|i| i.reason == ContextReason::Relevant)
    );

    // Relevant knowledge: the task-scoped finding leads, and no instruction is repeated.
    let relevant: Vec<_> = pack.items[2..].iter().collect();
    assert_eq!(relevant[0].memory.scope, w.task);
    assert!(relevant.iter().all(|i| i.memory.kind != Kind::Instruction));
    assert!(relevant.iter().all(|i| i.score.is_some()));
    assert!(
        !pack.prompt.contains("office plants"),
        "irrelevant memories are not included"
    );
    let scope_rank = |s: &Scope| allowed.iter().position(|a| a == s).unwrap();
    assert!(
        scope_rank(&relevant[0].memory.scope)
            < scope_rank(&relevant[relevant.len() - 1].memory.scope),
        "closer scopes are ranked ahead of distant ones"
    );
    assert_eq!(relevant.len(), 6);

    // Every item is rendered with a citation of its source.
    assert!(
        pack.prompt
            .starts_with("# Memory\n## Standing instructions\n")
    );
    assert!(pack.prompt.contains("## Relevant knowledge\n"));
    let bullets: Vec<&str> = pack
        .prompt
        .lines()
        .filter(|l| l.starts_with("- ["))
        .collect();
    assert_eq!(bullets.len(), pack.items.len());
    for (line, item) in bullets.iter().zip(&pack.items) {
        let citation = format!("(source: {}", item.memory.source.citation());
        assert!(line.contains(&citation), "{line} lacks {citation}");
        assert!(line.contains(&format!(
            "[{} | {}]",
            item.memory.kind,
            item.memory.scope.level()
        )));
    }
    assert!(pack.prompt.contains("(source: user settings/instructions)"));
    assert!(
        pack.prompt
            .contains("(source: document handbook/integrations.md)")
    );
    assert!(
        pack.prompt
            .contains(&format!("(source: task {})", w.request.task.unwrap()))
    );

    assert_eq!(pack.estimated_tokens, estimate_tokens(&pack.prompt));
    assert!(pack.estimated_tokens <= w.request.token_budget);
    assert_eq!((pack.omitted_instructions, pack.omitted_relevant), (0, 0));

    // Access is recorded for what was selected, and only that.
    for item in &pack.items {
        assert_eq!(
            svc.get(item.memory.id).await.unwrap().unwrap().access_count,
            1
        );
    }
}

#[tokio::test]
async fn context_never_exceeds_the_token_budget() {
    let (_db, svc) = service().await;
    let w = world();
    populate(&svc, &w).await;
    let full = svc.context_for(w.request.clone()).await.unwrap();
    let mut sizes = Vec::new();
    for budget in (0..=full.estimated_tokens + 20).step_by(3) {
        let pack = svc
            .context_for(ContextRequest {
                token_budget: budget,
                ..w.request.clone()
            })
            .await
            .unwrap();
        assert!(
            estimate_tokens(&pack.prompt) <= budget,
            "budget {budget} exceeded: {}",
            estimate_tokens(&pack.prompt)
        );
        assert_eq!(pack.estimated_tokens, estimate_tokens(&pack.prompt));
        assert_eq!(
            pack.items.len() + pack.omitted_instructions + pack.omitted_relevant,
            full.items.len()
        );
        assert_eq!(
            pack.prompt.lines().filter(|l| l.starts_with("- [")).count(),
            pack.items.len()
        );
        if pack.items.is_empty() {
            assert!(pack.prompt.is_empty());
        }
        sizes.push(pack.items.len());
    }
    assert_eq!(sizes[0], 0, "a zero budget yields an empty block");
    assert_eq!(*sizes.last().unwrap(), full.items.len());
    assert!(
        sizes.iter().any(|n| *n > 0 && *n < full.items.len()),
        "intermediate budgets pack a subset"
    );

    // With room for little, instructions are what survives.
    let tight = svc
        .context_for(ContextRequest {
            token_budget: 45,
            ..w.request.clone()
        })
        .await
        .unwrap();
    assert!(!tight.items.is_empty());
    assert_eq!(tight.items[0].reason, ContextReason::Instruction);
    assert!(tight.omitted_relevant > 0);
}

#[tokio::test]
async fn context_deduplicates_across_scopes_and_requires_a_scope() {
    let (_db, svc) = service().await;
    let w = world();
    let text = "Webhook payment retry uses idempotency keys derived from the event id.";
    create(&svc, note(w.company, Kind::Convention, text)).await;
    create(&svc, note(w.project, Kind::Convention, text)).await;
    create(&svc, note(w.shared, Kind::Fact, text)).await;

    let pack = svc.context_for(w.request.clone()).await.unwrap();
    assert_eq!(pack.items.len(), 1, "the same knowledge appears once");
    assert_eq!(
        pack.items[0].memory.scope, w.project,
        "from the closest scope"
    );
    assert_eq!(pack.prompt.matches("idempotency keys").count(), 1);

    let nothing = ContextRequest {
        query: "anything".into(),
        token_budget: 100,
        ..Default::default()
    };
    assert!(matches!(
        svc.context_for(nothing).await,
        Err(MemoryError::Invalid(_))
    ));

    // An empty store yields an empty block, not a header with nothing under it.
    let other = world();
    let pack = svc.context_for(other.request).await.unwrap();
    assert!(pack.items.is_empty() && pack.prompt.is_empty());
    assert_eq!(pack.estimated_tokens, 0);
}
