//! Knowledge Base documents in a company setup: they arrive with the same
//! readers or fewer, and through the policy a document added by hand passes.

mod common;

use aai_bundle::{BundleError, ItemKind, Limits, PlannedAction, to_json};
use aai_core::id::{CompanyId, EmployeeId};
use aai_memory::knowledge::{
    Audience, DocumentDraft, DocumentId, KnowledgeBase, Reader, SaveOutcome, Shown,
};
use aai_org::{NewCompany, NewDepartment, NewEmployee, RoleKind};
use common::{GITHUB_TOKEN, Install};

struct Source {
    install: Install,
    kb: KnowledgeBase,
    company: CompanyId,
}

fn with_knowledge(mut install: Install) -> (Install, KnowledgeBase) {
    let kb = KnowledgeBase::new(&install.db);
    install.bundle = install.bundle.clone().with_knowledge(kb.clone());
    (install, kb)
}

async fn hire(install: &Install, company: CompanyId, name: &str) -> EmployeeId {
    let new = NewEmployee::new(company, name, "Writer", RoleKind::Specialist);
    install.org.hire_employee(new).await.unwrap().id
}

impl Source {
    async fn new() -> Self {
        let (install, kb) = with_knowledge(Install::new().await);
        let company = install.org.create_company(NewCompany::named("Studio"));
        let company = company.await.unwrap().id;
        Self {
            install,
            kb,
            company,
        }
    }

    async fn save(&self, title: &str, body: &str, audience: Audience) -> DocumentId {
        let draft = DocumentDraft {
            title: title.into(),
            body: body.into(),
            file_name: None,
            audience,
        };
        let saved = self.kb.save(self.company, None, draft, "Olga").await;
        match saved.unwrap() {
            SaveOutcome::Saved { document, .. } => document.id,
            SaveOutcome::Refused { refusal } => panic!("{refusal:?}"),
        }
    }
}

#[tokio::test]
async fn documents_arrive_searchable_for_the_same_readers() {
    let src = Source::new().await;
    let org = &src.install.org;
    let sales = NewDepartment::new(src.company, "Sales");
    let sales = org.create_department(sales).await.unwrap().id;
    let mut ann = NewEmployee::new(src.company, "Ann", "Seller", RoleKind::Specialist);
    ann.department_id = Some(sales);
    org.hire_employee(ann).await.unwrap();
    let bob = hire(&src.install, src.company, "Bob").await;
    let gone = hire(&src.install, src.company, "Gone").await;

    let path = "Zebra files are in C:\\Users\\olga\\zebra";
    src.save("Everyone", path, Audience::Company).await;
    let department = Audience::Department {
        department: Some(sales),
    };
    src.save("Sales only", "Zebra discounts", department).await;
    let named = |employees| Audience::Employees { employees };
    src.save("Bob only", "Zebra salary", named(vec![bob, gone]))
        .await;
    src.save("Closed", "Zebra secrets", named(vec![gone])).await;
    org.retire_employee(gone).await.unwrap();

    // Without a word about the person, only what everybody may read.
    let plain = src.install.bundle.export_company(src.company).await;
    let plain = plain.unwrap();
    assert_eq!(
        (plain.documents.included, plain.documents.not_shown),
        (1, 3)
    );
    assert!(plain.notes.iter().any(|n| n.contains("3 Knowledge Base")));
    assert!(!to_json(&plain.bundle).unwrap().contains("Zebra salary"));

    let out = src
        .install
        .bundle
        .export_company_shown(src.company, Shown::All)
        .await
        .unwrap();
    assert_eq!((out.documents.included, out.documents.not_shown), (4, 0));
    let text = to_json(&out.bundle).unwrap();
    assert!(!text.contains(&bob.to_string()));

    let (dst, kb) = with_knowledge(Install::new().await);
    let owner = dst.owner().await;
    let mut plan = dst.bundle.preview_text(&text).await.unwrap();
    assert!(plan.warnings.iter().any(|w| w.contains("nobody can read")));
    plan.set_author("Olga");
    let report = dst.bundle.apply(&plan, &owner).await.unwrap();
    assert_eq!(report.documents.len(), 4);

    let company = report.company_id;
    let listed = kb.list(company, Shown::All).await.unwrap();
    let names: Vec<_> = listed.iter().map(|d| d.title.as_str()).collect();
    assert_eq!(names, ["Closed", "Bob only", "Sales only", "Everyone"]);
    assert!(listed.iter().all(|d| d.author == "Olga"));
    let first = kb.get(company, listed[3].id, Shown::All).await.unwrap();
    assert_eq!(first.unwrap().body, path, "as it was written");

    let people = dst.org.list_employees(company, false).await.unwrap();
    for (name, expected) in [
        ("Ann", ["Everyone", "Sales only"]),
        ("Bob", ["Bob only", "Everyone"]),
    ] {
        let employee = people.iter().find(|e| e.name == name).unwrap().id;
        let reader = Reader { company, employee };
        let found = kb.search_as(reader, "zebra", 10).await.unwrap();
        let mut found: Vec<_> = found.into_iter().map(|h| h.title).collect();
        found.sort();
        assert_eq!(found, expected, "{name}");
    }
}

#[tokio::test]
async fn an_import_refuses_what_could_not_be_added_and_takes_the_rest() {
    let src = Source::new().await;
    for title in ["Good", "Key", "Long", "Unwanted"] {
        src.save(title, "Some text", Audience::Company).await;
    }
    let out = src.install.bundle.export_company(src.company).await;
    let mut bundle = out.unwrap().bundle;
    bundle.integrity = None;
    let key_of = |title: &str| {
        let all = &bundle.payload.documents;
        all.iter().find(|d| d.title == title).unwrap().key.clone()
    };
    let unwanted = key_of("Unwanted");
    for d in &mut bundle.payload.documents {
        match d.title.as_str() {
            "Key" => d.body = format!("The token is {GITHUB_TOKEN}"),
            "Long" => d.body = "word ".repeat(50_000),
            _ => {}
        }
    }

    let (dst, kb) = with_knowledge(Install::new().await);
    let owner = dst.owner().await;
    let mut plan = dst.bundle.preview(bundle.clone()).await.unwrap();
    let skipped = |title: &str| {
        let mut documents = plan.items.iter().filter(|i| i.kind == ItemKind::Document);
        match &documents.find(|i| i.label == title).unwrap().action {
            PlannedAction::Skip(why) => why.clone(),
            other => panic!("{title}: {other:?}"),
        }
    };
    assert!(skipped("Key").contains("password or an access key"));
    assert!(!skipped("Key").contains(GITHUB_TOKEN));
    assert!(skipped("Long").contains("the limit is 200000"));
    plan.exclude(&unwanted).unwrap();
    let report = dst.bundle.apply(&plan, &owner).await.unwrap();
    assert_eq!(report.skipped.len(), 3, "{:?}", report.skipped);
    let listed = kb.list(report.company_id, Shown::All).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "Good");

    // Readers must be in the file.
    bundle.payload.documents[0].readers =
        aai_bundle::model::ReadersDef::Employees(vec!["e99".into()]);
    let err = dst.bundle.preview(bundle).await.unwrap_err();
    assert!(matches!(err, BundleError::Rejected(_)), "{err}");
}

#[tokio::test]
async fn the_review_cuts_long_titles_in_rows_and_warnings() {
    let src = Source::new().await;
    src.save("Prices", "Some text", Audience::Company).await;
    let out = src.install.bundle.export_company(src.company).await;
    let mut bundle = out.unwrap().bundle;
    bundle.integrity = None;
    bundle.payload.documents[0].title = "żółw ".repeat(100_000);
    let (dst, _) = with_knowledge(Install::new().await);
    let plan = dst.bundle.preview(bundle.clone()).await.unwrap();
    let row = plan.items.iter().find(|i| i.kind == ItemKind::Document);
    let row = row.unwrap();
    assert_eq!(row.label.chars().count(), Limits::default().max_short_chars);
    assert!(row.label.ends_with('…'));
    assert!(matches!(&row.action, PlannedAction::Skip(why) if why.contains("name is longer")));

    // Accepted by the policy, but longer than the screen is to show.
    let document = &mut bundle.payload.documents[0];
    document.title = "t".repeat(150);
    document.readers = aai_bundle::model::ReadersDef::Employees(Vec::new());
    let mut limited = dst.bundle.clone();
    limited.limits.max_short_chars = 100;
    let plan = limited.preview(bundle).await.unwrap();
    let warned = plan.warnings.iter().find(|w| w.contains("nobody can read"));
    let warned = warned.unwrap();
    assert!(!warned.contains(&"t".repeat(100)), "{warned}");
    assert!(warned.contains(&format!("{}…", "t".repeat(99))));
}

#[tokio::test]
async fn documents_that_do_not_fit_are_named() {
    let mut src = Source::new().await;
    src.save("Small", "Some text", Audience::Company).await;
    let big = "word ".repeat(1_000);
    src.save("Big", &big, Audience::Company).await;
    src.install.bundle = src.install.bundle.clone().with_limits(Limits {
        max_document_bytes: 2_000,
        ..Limits::default()
    });
    let out = src.install.bundle.export_company(src.company).await;
    let out = out.unwrap();
    assert_eq!(out.documents.included, 1);
    assert_eq!(out.documents.left_out, ["Big"]);
    assert!(out.notes.iter().any(|n| n.contains("\"Big\"")));
}

#[tokio::test]
async fn a_company_without_documents_exports_as_before() {
    let src = Source::new().await;
    let out = src.install.bundle.export_company(src.company).await;
    let text = to_json(&out.unwrap().bundle).unwrap();
    assert!(!text.contains("\"documents\""), "{text}");
}
