//! The Knowledge Base: who may read a document, that the rule holds on search
//! and on read and follows every change, and that deleting removes the text.

use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_memory::knowledge::{
    Audience, DocumentDraft, DocumentId, DocumentInfo, KnowledgeBase, MAX_BODY_CHARS,
    MAX_DOCUMENTS, Reader, SaveOutcome, SaveRefusal, Shown,
};
use aai_storage::Db;

struct World {
    db: Db,
    kb: KnowledgeBase,
    company: CompanyId,
    other: CompanyId,
    sales: DepartmentId,
    support: DepartmentId,
    /// In sales.
    ann: Reader,
    /// In support.
    ben: Reader,
    /// In the other company.
    eve: Reader,
}

async fn company(db: &Db, name: &str) -> CompanyId {
    let id = CompanyId::new();
    sqlx::query("INSERT INTO companies (id, name, created_at, updated_at) VALUES (?, ?, '', '')")
        .bind(id.to_string())
        .bind(name)
        .execute(db.pool())
        .await
        .unwrap();
    id
}

async fn department(db: &Db, company: CompanyId, name: &str) -> DepartmentId {
    let id = DepartmentId::new();
    sqlx::query("INSERT INTO departments (id, company_id, name, created_at) VALUES (?, ?, ?, '')")
        .bind(id.to_string())
        .bind(company.to_string())
        .bind(name)
        .execute(db.pool())
        .await
        .unwrap();
    id
}

async fn employee(db: &Db, company: CompanyId, department: Option<DepartmentId>) -> Reader {
    let employee = EmployeeId::new();
    sqlx::query(
        "INSERT INTO employees (id, company_id, department_id, name, title, role_kind, status, created_at)
         VALUES (?, ?, ?, 'N', 'T', 'specialist', 'available', '')",
    )
    .bind(employee.to_string())
    .bind(company.to_string())
    .bind(department.map(|d| d.to_string()))
    .execute(db.pool())
    .await
    .unwrap();
    Reader { company, employee }
}

fn draft(title: &str, body: &str, audience: Audience) -> DocumentDraft {
    DocumentDraft {
        title: title.into(),
        body: body.into(),
        file_name: None,
        audience,
    }
}

fn only(readers: &[Reader]) -> Audience {
    Audience::Employees {
        employees: readers.iter().map(|r| r.employee).collect(),
    }
}

fn members(department: DepartmentId) -> Audience {
    Audience::Department {
        department: Some(department),
    }
}

impl World {
    async fn new() -> Self {
        let db = Db::open_in_memory().await.unwrap();
        let (a, b) = (company(&db, "A").await, company(&db, "B").await);
        let sales = department(&db, a, "Sales").await;
        let support = department(&db, a, "Support").await;
        Self {
            kb: KnowledgeBase::new(&db),
            ann: employee(&db, a, Some(sales)).await,
            ben: employee(&db, a, Some(support)).await,
            eve: employee(&db, b, None).await,
            db,
            company: a,
            other: b,
            sales,
            support,
        }
    }

    async fn save(&self, d: DocumentDraft) -> DocumentInfo {
        saved(self.kb.save(self.company, None, d, "Owner").await.unwrap())
    }

    async fn edit(&self, id: DocumentId, version: u32, d: DocumentDraft) -> SaveOutcome {
        let replacing = Some((id, version));
        self.kb
            .save(self.company, replacing, d, "Owner")
            .await
            .unwrap()
    }

    async fn refused(&self, d: DocumentDraft) -> SaveRefusal {
        match self.kb.save(self.company, None, d, "Owner").await.unwrap() {
            SaveOutcome::Refused { refusal } => refusal,
            SaveOutcome::Saved { .. } => panic!("saved"),
        }
    }

    /// Whether `who` reaches the document, which must be the same by search,
    /// by read and in what is handed over unasked.
    async fn reads(&self, who: Reader, id: DocumentId, word: &str) -> bool {
        let found = self.kb.search_as(who, word, 10).await.unwrap();
        let by_search = found.iter().any(|h| h.document == id);
        let by_read = self.kb.read_as(who, id, 1).await.unwrap().is_some();
        let suggested = self.kb.suggest_as(who, word, 10).await.unwrap();
        assert_eq!(by_search, by_read, "search and read disagree");
        assert_eq!(by_search, suggested.iter().any(|h| h.document == id));
        by_read
    }

    async fn sql(&self, sql: &'static str, binds: &[String]) {
        let mut q = sqlx::query(sql);
        for b in binds {
            q = q.bind(b.clone());
        }
        q.execute(self.db.pool()).await.unwrap();
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.db.pool())
            .await
            .unwrap()
    }
}

#[track_caller]
fn saved(o: SaveOutcome) -> DocumentInfo {
    match o {
        SaveOutcome::Saved { document, .. } => document,
        SaveOutcome::Refused { refusal } => panic!("{refusal:?}"),
    }
}

#[tokio::test]
async fn each_audience_reaches_exactly_its_readers() {
    let w = World::new().await;
    let everyone = draft("Holidays", "Everyone gets a zebra day", Audience::Company);
    let all = w.save(everyone).await;
    let sales = draft("Discounts", "A zebra discount", members(w.sales));
    let dept = w.save(sales).await;
    let named = w
        .save(draft("Pay", "The zebra bonus", only(&[w.ben])))
        .await;

    assert!(w.reads(w.ann, all.id, "zebra").await && w.reads(w.ben, all.id, "zebra").await);
    assert!(w.reads(w.ann, dept.id, "zebra").await && !w.reads(w.ben, dept.id, "zebra").await);
    assert!(!w.reads(w.ann, named.id, "zebra").await && w.reads(w.ben, named.id, "zebra").await);
    // Another company, and a company and an employee that do not belong together.
    let eve_here = Reader {
        company: w.company,
        ..w.eve
    };
    let ann_there = Reader {
        company: w.other,
        ..w.ann
    };
    for id in [all.id, dept.id, named.id] {
        for who in [w.eve, eve_here, ann_there] {
            assert!(!w.reads(who, id, "zebra").await);
        }
    }
}

#[tokio::test]
async fn access_follows_the_organisation_and_the_document_at_once() {
    let w = World::new().await;
    let text = |audience| draft("Plan", "The walrus plan", audience);
    let doc = w.save(text(members(w.sales))).await;
    assert!(w.reads(w.ann, doc.id, "walrus").await);

    // Ann and Ben swap departments.
    let move_to = "UPDATE employees SET department_id = ? WHERE id = ?";
    let (ann, ben) = (w.ann.employee.to_string(), w.ben.employee.to_string());
    w.sql(move_to, &[w.support.to_string(), ann.clone()]).await;
    w.sql(move_to, &[w.sales.to_string(), ben]).await;
    assert!(!w.reads(w.ann, doc.id, "walrus").await);
    assert!(w.reads(w.ben, doc.id, "walrus").await);

    // The owner gives it to Ann by name instead.
    saved(w.edit(doc.id, 1, text(only(&[w.ann]))).await);
    assert!(w.reads(w.ann, doc.id, "walrus").await);
    assert!(!w.reads(w.ben, doc.id, "walrus").await);

    // Whoever left reads nothing, also not what is for the whole company.
    let set = "UPDATE employees SET status = ? WHERE id = ?";
    for (version, status) in [(2, "retired"), (3, "suspended")] {
        w.sql(set, &["available".into(), ann.clone()]).await;
        assert!(w.reads(w.ann, doc.id, "walrus").await);
        w.sql(set, &[status.into(), ann.clone()]).await;
        assert!(!w.reads(w.ann, doc.id, "walrus").await, "{status}");
        saved(w.edit(doc.id, version, text(Audience::Company)).await);
        assert!(!w.reads(w.ann, doc.id, "walrus").await, "{status}");
        assert!(w.reads(w.ben, doc.id, "walrus").await);
    }
}

#[tokio::test]
async fn losing_the_department_or_the_readers_closes_a_document() {
    let w = World::new().await;
    let a = w
        .save(draft("Dept", "The heron file", members(w.support)))
        .await;
    let b = w
        .save(draft("Named", "The heron note", only(&[w.ann])))
        .await;
    let gone = w.support.to_string();
    w.sql("DELETE FROM departments WHERE id = ?", &[gone]).await;
    // Ben now has no department, like the document.
    assert!(!w.reads(w.ben, a.id, "heron").await);
    let gone = w.ann.employee.to_string();
    w.sql("DELETE FROM employees WHERE id = ?", &[gone]).await;
    assert!(!w.reads(w.ben, b.id, "heron").await);

    let listed = w.kb.list(w.company, Shown::All).await.unwrap();
    let audience = |id| listed.iter().find(|d| d.id == id).unwrap().audience.clone();
    assert_eq!(audience(a.id), Audience::Department { department: None });
    assert_eq!(audience(b.id), only(&[]));
    let open = w.kb.list(w.company, Shown::WholeCompanyOnly).await.unwrap();
    assert!(open.is_empty());
}

#[tokio::test]
async fn editing_and_deleting_take_the_old_text_out_of_the_index() {
    let w = World::new().await;
    let doc = w
        .save(draft("Old", "The albatross clause", Audience::Company))
        .await;
    let next = draft("New", "The pelican clause", Audience::Company);
    let v2 = saved(w.edit(doc.id, 1, next.clone()).await);
    assert_eq!((v2.id, v2.version), (doc.id, 2));
    let old = w.kb.search_as(w.ann, "albatross", 5).await.unwrap();
    assert!(old.is_empty());
    assert!(w.reads(w.ann, doc.id, "pelican").await);
    // A second editor who still has version 1 does not overwrite it.
    let refusal = SaveRefusal::ChangedMeanwhile;
    let late = w.edit(doc.id, 1, next).await;
    assert_eq!(late, SaveOutcome::Refused { refusal });

    assert!(!w.kb.delete(w.other, doc.id).await.unwrap(), "not theirs");
    assert!(w.kb.delete(w.company, doc.id).await.unwrap());
    assert!(!w.reads(w.ann, doc.id, "pelican").await);
    let person = w.kb.search(w.company, "pelican", Shown::All, 5).await;
    assert!(person.unwrap().is_empty());
    let leftovers = "SELECT (SELECT COUNT(*) FROM knowledge_fts)
        + (SELECT COUNT(*) FROM knowledge_passages) + (SELECT COUNT(*) FROM knowledge_readers)";
    assert_eq!(w.count(leftovers).await, 0);
    // Not even in the raw pages of the index.
    let raw = "SELECT COUNT(*) FROM knowledge_fts_data
        WHERE instr(block, CAST('pelican' AS BLOB)) OR instr(block, CAST('albatross' AS BLOB))";
    assert_eq!(w.count(raw).await, 0);

    // Deleting a company does the same.
    w.save(draft("Again", "The pelican returns", only(&[w.ann])))
        .await;
    assert!(w.count(leftovers).await > 0);
    let gone = w.company.to_string();
    w.sql("DELETE FROM companies WHERE id = ?", &[gone]).await;
    assert_eq!(w.count(leftovers).await, 0);
}

#[tokio::test]
async fn credentials_and_wrong_sizes_are_refused_and_nothing_is_stored() {
    let w = World::new().await;
    let everyone = |t: &str, b: &str| draft(t, b, Audience::Company);
    let key = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
    for d in [
        everyone("Deploy", &format!("Use {key} to deploy")),
        everyone(&key, "How to deploy"),
        everyone("Database", "postgres://admin:s3cr3tpw9@db.local/main"),
    ] {
        match w.refused(d).await {
            SaveRefusal::HoldsSecret { what } => assert!(!what.contains("ghp_")),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(w.refused(everyone(" ", "Text")).await, SaveRefusal::NoTitle);
    assert_eq!(w.refused(everyone("T", " \n--")).await, SaveRefusal::NoText);
    assert!(matches!(
        w.refused(everyone(&"t".repeat(201), "Text")).await,
        SaveRefusal::TitleTooLong { .. }
    ));
    let too_long = format!("{}end", "word ".repeat(MAX_BODY_CHARS / 5));
    assert!(matches!(
        w.refused(everyone("T", &too_long)).await,
        SaveRefusal::TooLong { .. }
    ));
    let nobody = w.refused(draft("T", "Text", only(&[]))).await;
    assert_eq!(nobody, SaveRefusal::NoReaders);
    // Readers of another company, among our own, and another company's department.
    let foreign = w.refused(draft("T", "Text", only(&[w.ann, w.eve]))).await;
    assert_eq!(foreign, SaveRefusal::ReaderNotFound);
    let theirs = department(&w.db, w.other, "Theirs").await;
    let foreign = w.refused(draft("T", "Text", members(theirs))).await;
    assert_eq!(foreign, SaveRefusal::ReaderNotFound);
    let stored = w.count("SELECT COUNT(*) FROM knowledge_documents").await;
    assert_eq!(stored, 0, "a refusal leaves nothing behind");

    // What is only probably a password is hidden, and the owner is told.
    let text = "The guest wifi has password: correcthorsebattery and is slow.";
    let wifi = everyone("Wifi", text);
    let outcome = w.kb.save(w.company, None, wifi, "Owner").await.unwrap();
    let SaveOutcome::Saved {
        document,
        hidden_values: 1,
    } = outcome
    else {
        panic!("{outcome:?}");
    };
    let kept = w.kb.read_as(w.ann, document.id, 1).await.unwrap().unwrap();
    assert!(!kept.text.contains("correcthorse") && kept.text.contains("is slow"));

    for i in 1..MAX_DOCUMENTS {
        w.save(everyone(&format!("Doc {i}"), "Text")).await;
    }
    assert!(matches!(
        w.refused(everyone("One more", "Text")).await,
        SaveRefusal::TooMany { .. }
    ));
}

#[tokio::test]
async fn a_long_document_is_read_part_by_part() {
    let w = World::new().await;
    let body: String = (1..=400)
        .map(|i| format!("Rule {i}: every rule has a number and a reason, this one too.\n\n"))
        .collect();
    let doc = w.save(draft("Rules", &body, Audience::Company)).await;
    let mut text = String::new();
    let mut from = 1;
    loop {
        let read = w.kb.read_as(w.ann, doc.id, from).await.unwrap().unwrap();
        assert_eq!(read.first, from);
        text.push_str(&read.text);
        if read.last == read.parts {
            break;
        }
        from = read.last + 1;
    }
    assert!(from > 1, "it did not fit in one read");
    assert_eq!(text, body.trim_end());
    let past = w.kb.read_as(w.ann, doc.id, 9_999).await.unwrap();
    assert!(past.is_none());

    let hits = w.kb.search_as(w.ann, "rule reason", 10).await.unwrap();
    assert_eq!(hits.len(), 3, "one document does not fill the results");
    let hits = w.kb.search_as(w.ann, "\"377\" OR *", 1).await.unwrap();
    assert!(hits[0].text.contains("Rule 377:"));
}

#[tokio::test]
async fn search_finds_other_word_endings_and_suggests_only_what_fits() {
    let w = World::new().await;
    let text = "Prośbę o urlop składa się dwa tygodnie wcześniej.";
    let doc = w
        .save(draft("Zasady urlopowe", text, Audience::Company))
        .await;
    for q in ["urlopy", "URLOPU", "prosba", "zasada"] {
        let hits = w.kb.search_as(w.ann, q, 5).await.unwrap();
        assert_eq!(hits.len(), 1, "{q}");
    }
    let nothing = w.kb.search_as(w.ann, "", 5).await.unwrap();
    assert!(nothing.is_empty());
    let ask = "Ile wcześniej mam poprosić o urlop?";
    let fits = w.kb.suggest_as(w.ann, ask, 3).await.unwrap();
    assert_eq!(fits[0].document, doc.id);
    // One shared word in a longer text is chance.
    let other = "Przygotuj raport sprzedaży za wrzesień, bez urlopów";
    let chance = w.kb.suggest_as(w.ann, other, 3).await.unwrap();
    assert!(chance.is_empty());
}

#[tokio::test]
async fn what_was_handed_over_is_kept_apart_from_what_became_of_it() {
    use aai_memory::knowledge::{HandedOver, SourceState, Work};
    let w = World::new().await;
    let open = w
        .save(draft("Prices", "Kettle 20", Audience::Company))
        .await;
    let twin = w.save(draft("prices", "Kettle 99", only(&[w.ann]))).await;
    let gone = w.save(draft("Old", "Kettle 5", Audience::Company)).await;
    let given: Vec<HandedOver> =
        w.kb.search_as(w.ann, "kettle", 9)
            .await
            .unwrap()
            .iter()
            .map(HandedOver::from)
            .collect();
    assert_eq!(given.len(), 3);
    let work = Work::Reply("r1".into());
    for _ in 0..2 {
        w.kb.record_handed_over(w.company, &work, &given)
            .await
            .unwrap();
    }
    let sources = async |company, shown| {
        let all = w.kb.sources(company, std::slice::from_ref(&work), shown);
        all.await.unwrap().remove(&work)
    };
    let find = |s: &aai_memory::knowledge::Sources, id| {
        s.documents.iter().find(|d| d.document == id).cloned()
    };

    let all = sources(w.company, Shown::All).await.unwrap();
    assert_eq!((all.documents.len(), all.hidden), (3, 0));
    let shown = find(&all, open.id).unwrap();
    assert!(shown.same_name && find(&all, twin.id).unwrap().same_name);
    assert_eq!(shown.parts, [(1, 1)]);
    assert_eq!(shown.state, SourceState::Unchanged);

    // Who sees only documents for everyone is not told the other's name.
    let some = sources(w.company, Shown::WholeCompanyOnly).await.unwrap();
    assert_eq!((some.documents.len(), some.hidden), (2, 1));
    assert!(find(&some, twin.id).is_none());
    assert!(!find(&some, open.id).unwrap().same_name);
    assert!(sources(w.other, Shown::All).await.is_none());

    w.edit(open.id, 1, draft("Prices", "Kettle 30", Audience::Company))
        .await;
    w.kb.delete(w.company, gone.id).await.unwrap();
    let all = sources(w.company, Shown::All).await.unwrap();
    assert_eq!(find(&all, open.id).unwrap().state, SourceState::Changed);
    let old = find(&all, gone.id).unwrap();
    assert_eq!((old.state, old.saved_at), (SourceState::Deleted, None));
    let some = sources(w.company, Shown::WholeCompanyOnly).await.unwrap();
    assert_eq!((some.documents.len(), some.hidden), (1, 2));
}

#[tokio::test]
async fn the_lengths_of_the_parts_cover_the_text() {
    let w = World::new().await;
    let text = "Zażółć gęślą jaźń. ".repeat(400);
    let id = w.save(draft("Long", &text, Audience::Company)).await.id;
    let doc = w.kb.get(w.company, id, Shown::All).await.unwrap().unwrap();
    assert!(doc.part_chars.len() > 1);
    assert_eq!(
        doc.part_chars.iter().sum::<usize>(),
        doc.body.chars().count()
    );
}
