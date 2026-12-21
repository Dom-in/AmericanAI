//! Which Knowledge Base documents an answer was given, as the app recorded
//! it, and that a work record does not show their text to people who may not
//! open them. Everything goes through what the desktop app can do.

mod chat_world;

use aai_app::knowledge::{
    Audience, DocumentDraft, DocumentInfo, KnowledgeSave, NOT_SHOWN, SaveOutcome, SourceState,
};
use aai_app::rewind::RewindRequest;
use aai_core::id::EmployeeId;
use aai_gateway::{ContentPart, MockStep};
use aai_security::{Actor, CompanyScope, NewCredential, NewUser, Role, Secret};
use chat_world::{PASSWORD, World, call, world};
use serde_json::json;

async fn viewer(w: &World) -> Actor {
    let new = NewUser {
        display_name: "Vic".into(),
        role: Role::Viewer,
        scope: CompanyScope::only([w.company]),
        credential: NewCredential::password(PASSWORD),
    };
    let user = w.core.security.create_user(&w.owner, new).await.unwrap();
    let secret = Secret::new(PASSWORD.to_string());
    w.authority.login(user.id, &secret).await.unwrap().0.actor()
}

async fn save(w: &World, title: &str, body: &str, audience: Audience) -> DocumentInfo {
    let save = KnowledgeSave {
        replacing: None,
        draft: DocumentDraft {
            title: title.into(),
            body: body.into(),
            file_name: None,
            audience,
        },
    };
    let saved = w.core.knowledge_save(&w.owner, w.company, save).await;
    match saved.unwrap() {
        SaveOutcome::Saved { document, .. } => document,
        SaveOutcome::Refused { refusal } => panic!("{refusal:?}"),
    }
}

fn only(who: EmployeeId) -> Audience {
    Audience::Employees {
        employees: vec![who],
    }
}

#[tokio::test]
async fn an_answer_shows_what_was_handed_over_and_a_viewer_not_the_text() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let open = save(&w, "Prices", "The zebra costs 20.", Audience::Company).await;
    let pay = save(&w, "Pay", "Zebra keepers earn 7000.", only(ada)).await;
    save(&w, "Unrelated", "Nothing of the sort.", Audience::Company).await;

    w.mock
        .push(call("knowledge_search", json!({ "query": "zebra" })));
    // The engine does not run a call twice, and knows it by its id.
    let mut read = call("knowledge_read", json!({ "document_id": pay.id }));
    if let MockStep::Respond(answer) = &mut read
        && let [ContentPart::ToolCall { id, .. }] = &mut answer.message.content[..]
    {
        *id = "c2".into();
    }
    w.mock.push(read);
    w.mock.push(MockStep::Text(
        "It is 7. (source: \"Zebra handbook\")".into(),
    ));
    w.say(ada, "What about the zebra?").await;
    let page = w.until(ada, |p| p.messages.len() == 2).await;

    // The app's own record: not the handbook the answer made up.
    let sources = &page.replies[0].sources;
    let mut named: Vec<_> = sources.documents.iter().map(|s| s.document).collect();
    named.sort_by_key(|d| *d != open.id);
    assert_eq!(named, [open.id, pay.id]);
    assert_eq!(sources.hidden, 0);
    assert!(
        sources
            .documents
            .iter()
            .all(|s| s.state == SourceState::Unchanged && !s.same_name)
    );

    let run = page.replies[0].run_id.expect("the answer has a run");
    let owners = w.core.run_detail(&w.owner, run).await.unwrap();
    assert_eq!(&owners.sources, sources);
    let text = serde_json::to_string(&owners).unwrap();
    assert!(text.contains("earn 7000") && !text.contains(NOT_SHOWN));

    let vic = viewer(&w).await;
    let seen = w.core.run_detail(&vic, run).await.unwrap();
    assert_eq!((seen.sources.documents.len(), seen.sources.hidden), (1, 1));
    assert_eq!(seen.sources.documents[0].document, open.id);
    let text = serde_json::to_string(&seen).unwrap();
    assert!(!text.contains("earn 7000"), "{text}");
    assert!(!text.contains("costs 20"), "{text}");
    // Both results, in the transcript and in the list of calls.
    assert_eq!(text.matches(NOT_SHOWN).count(), 4, "{text}");

    // The steps a rewind set aside keep the same rule.
    assert!(w.core.wait_for_idle(chat_world::WAIT).await);
    let back = RewindRequest {
        run_id: run,
        to_step: 1,
        instruction: None,
        force: false,
        resume: false,
    };
    w.core.rewind_run(&w.owner, back).await.unwrap();
    let branches = async |who| {
        let b = w.core.run_rewinds(who, run).await.unwrap();
        assert_eq!(b.len(), 1);
        serde_json::to_string(&b).unwrap()
    };
    assert!(branches(&w.owner).await.contains("earn 7000"));
    let theirs = branches(&vic).await;
    assert!(!theirs.contains("earn 7000"), "{theirs}");
    assert!(theirs.contains(NOT_SHOWN), "{theirs}");
    let kept = serde_json::to_string(&w.core.run_detail(&vic, run).await.unwrap()).unwrap();
    assert!(!kept.contains("earn 7000") && !kept.contains("costs 20"));
}

#[tokio::test]
async fn documents_with_the_same_name_are_told_apart() {
    let w = world().await;
    let ada = w.hire("Ada").await;
    let first = save(&w, "Prices", "The zebra costs 20.", Audience::Company).await;
    let second = save(&w, "prices", "The zebra costs 30.", Audience::Company).await;
    w.mock
        .push(call("knowledge_read", json!({ "document_id": second.id })));
    w.mock
        .push(MockStep::Text("30. (source: \"Prices\")".into()));
    w.say(ada, "What does the zebra cost?").await;
    let page = w.until(ada, |p| p.messages.len() == 2).await;
    let sources = &page.replies[0].sources.documents;
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].document, second.id);
    assert_ne!(sources[0].document, first.id);
    assert!(sources[0].same_name);
    assert_eq!(sources[0].saved_at, Some(second.updated_at));

    // Deleted since: still told, no longer openable.
    w.core
        .knowledge_delete(&w.owner, w.company, second.id)
        .await
        .unwrap();
    let page = w.page(ada).await;
    let source = &page.replies[0].sources.documents[0];
    assert_eq!(
        (source.state, source.saved_at),
        (SourceState::Deleted, None)
    );
}
