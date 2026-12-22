//! Company bundles (export, import as a new company) and plain exports.

mod common;

use aai_backup::export::{
    COMPANY_EXPORT_FORMAT, COMPANY_EXPORT_VERSION, EventExportFilter, ImportOptions, TabularFormat,
};
use aai_backup::{BackupError, Control};
use common::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn is_uuid_at(b: &[u8]) -> bool {
    b.len() >= 36
        && b[..36].iter().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// Every UUID occurring anywhere in `text`.
fn uuids_in(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i + 36 <= b.len() {
        if is_uuid_at(&b[i..]) {
            found.push(text[i..i + 36].to_string());
            i += 36;
        } else {
            i += 1;
        }
    }
    found
}

/// The bundle's tables with every id replaced by the order of its first
/// appearance: two bundles are equal in this form exactly when they hold the
/// same data with the same internal references, whatever the ids are.
fn canonical_tables(bundle: &Value) -> String {
    // Sequence numbers are regenerated on import (rows keep their order).
    let mut tables = bundle["tables"].clone();
    for rows in tables.as_object_mut().unwrap().values_mut() {
        for row in rows.as_array_mut().unwrap() {
            row.as_object_mut().unwrap().remove("seq");
        }
    }
    let text = serde_json::to_string(&tables).unwrap();
    let mut ordinals: HashMap<String, usize> = HashMap::new();
    let mut out = String::new();
    let b = text.as_bytes();
    let mut i = 0;
    let mut plain_from = 0;
    while i + 36 <= b.len() {
        if is_uuid_at(&b[i..]) {
            out.push_str(&text[plain_from..i]);
            let next = ordinals.len();
            let n = *ordinals.entry(text[i..i + 36].to_string()).or_insert(next);
            out.push_str(&format!("<id {n}>"));
            i += 36;
            plain_from = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&text[plain_from..]);
    out
}

fn write_bundle(dir: &Path, name: &str, bundle: &Value) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec(bundle).unwrap()).unwrap();
    path
}

#[tokio::test]
async fn a_company_is_exported_and_imported_as_a_new_company_with_fresh_ids() {
    let env = Env::new();
    let db = env.open_db().await;
    let acme = seed_company(db.pool(), "Acme").await;
    let other = seed_company(db.pool(), "Other Co").await;
    // Data that belongs to the company but is not carried by a bundle.
    sqlx::query("INSERT INTO notifications (id, kind, title, body, created_at) VALUES (?, 'info', 't', 'b', ?)")
        .bind(new_id()).bind(T).execute(db.pool()).await.ok();
    let service = env.service(&db);
    let exports = env.dir.path().join("exports");
    std::fs::create_dir_all(&exports).unwrap();

    let bundle_path = exports.join("acme.json");
    let exported = service
        .export_company(&acme.id, &bundle_path, &Control::new())
        .await
        .unwrap();
    assert_eq!(exported.company_name, "Acme");
    assert_eq!(
        exported.size_bytes,
        std::fs::metadata(&bundle_path).unwrap().len()
    );
    for (table, rows) in [
        ("companies", 1),
        ("departments", 2),
        ("employees", 3),
        ("projects", 1),
        ("tasks", 3),
        ("task_dependencies", 1),
        ("task_status_history", 3),
        ("task_links", 1),
        ("memories", 4),
        ("comms_channels", 1),
        ("comms_members", 3),
        ("comms_messages", 3),
        // One "no package" row for each employee.
        ("employee_package_origins", 3),
    ] {
        assert_eq!(exported.rows.get(table).copied(), Some(rows), "{table}");
    }
    // An existing file is never overwritten, and an unknown company is an error.
    assert!(
        service
            .export_company(&acme.id, &bundle_path, &Control::new())
            .await
            .is_err()
    );
    assert!(matches!(
        service
            .export_company(&new_id(), &exports.join("nobody.json"), &Control::new())
            .await,
        Err(BackupError::NotFound { .. })
    ));
    assert!(!exports.join("nobody.json").exists());

    // The documented format.
    let bundle = read_json(&bundle_path);
    assert_eq!(bundle["format"], COMPANY_EXPORT_FORMAT);
    assert_eq!(bundle["version"], COMPANY_EXPORT_VERSION);
    assert_eq!(bundle["company_id"], acme.id.as_str());
    assert!(bundle["schema"].as_array().is_some_and(|s| !s.is_empty()));
    assert!(
        bundle["not_included"]
            .as_array()
            .is_some_and(|s| !s.is_empty())
    );
    assert!(
        bundle["not_included"]
            .to_string()
            .contains("knowledge_documents"),
        "documents are not in this format, and it says so"
    );
    assert_eq!(
        bundle["tables"]["companies"][0]["monthly_budget_usd"],
        json!(12.5)
    );
    // Nothing of the other company leaked into it.
    let bundle_text = std::fs::read_to_string(&bundle_path).unwrap();
    for foreign in std::iter::once(&other.id)
        .chain(&other.employees)
        .chain(&other.tasks)
        .chain(&other.departments)
    {
        assert!(!bundle_text.contains(foreign.as_str()));
    }

    // Import into the same database: a NEW company next to the untouched original.
    let before = dump(db.pool(), BACKUP_TABLES).await;
    let imported = service
        .import_company(&bundle_path, &ImportOptions::default(), &Control::new())
        .await
        .unwrap();
    assert_eq!(imported.source_company_id, acme.id);
    assert_ne!(imported.company_id, acme.id);
    assert_eq!(
        imported.company_name, "Acme (imported)",
        "an existing name is never reused silently"
    );
    assert_eq!(imported.rows, exported.rows);
    let after = dump(db.pool(), BACKUP_TABLES).await;
    for (table, rows) in &before {
        let now: HashSet<&String> = after[table].iter().collect();
        assert!(
            rows.iter().all(|r| now.contains(r)),
            "{table}: every existing row is still there, unchanged"
        );
    }
    assert_eq!(count(db.pool(), "SELECT COUNT(*) FROM companies").await, 3);

    // Every id is fresh: nothing the new company holds mentions an id of the original.
    let reexport_path = exports.join("acme-imported.json");
    service
        .export_company(&imported.company_id, &reexport_path, &Control::new())
        .await
        .unwrap();
    let reexport_text = std::fs::read_to_string(&reexport_path).unwrap();
    let old_ids: HashSet<String> = uuids_in(&serde_json::to_string(&bundle["tables"]).unwrap())
        .into_iter()
        .collect();
    let new_ids: HashSet<String> =
        uuids_in(&serde_json::to_string(&read_json(&reexport_path)["tables"]).unwrap())
            .into_iter()
            .collect();
    assert_eq!(old_ids.len(), new_ids.len());
    assert!(
        old_ids.is_disjoint(&new_ids),
        "no id is shared between the original and the copy"
    );
    assert_eq!(imported.ids_remapped as usize, old_ids.len());
    assert!(!reexport_text.contains(&acme.id));

    // ...and all references were remapped consistently: apart from the ids and the name the copy is identical.
    let mut original = bundle.clone();
    original["tables"]["companies"][0]["name"] = json!("Acme (imported)");
    assert_eq!(
        canonical_tables(&read_json(&reexport_path)),
        canonical_tables(&original)
    );

    // Spot checks through SQL, the way the application will read it.
    let new_company = &imported.company_id;
    let q = |sql: &'static str| {
        let pool = db.pool().clone();
        let id = new_company.clone();
        async move {
            sqlx::query_scalar::<_, i64>(sql)
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(q("SELECT COUNT(*) FROM employees e JOIN departments d ON d.id = e.department_id WHERE e.company_id = ?1 AND d.company_id = ?1").await, 3);
    assert_eq!(q("SELECT COUNT(*) FROM employees e JOIN employees m ON m.id = e.manager_id WHERE e.company_id = ?1 AND m.company_id = ?1").await, 2);
    assert_eq!(q("SELECT COUNT(*) FROM departments d JOIN employees h ON h.id = d.head_id WHERE d.company_id = ?1 AND h.company_id = ?1").await, 1);
    assert_eq!(q("SELECT COUNT(*) FROM tasks t JOIN tasks p ON p.id = t.parent_id WHERE t.company_id = ?1 AND p.company_id = ?1").await, 1);
    assert_eq!(q("SELECT COUNT(*) FROM tasks t JOIN employees e ON e.id = t.assignee_id WHERE t.company_id = ?1 AND e.company_id = ?1").await, 3);
    assert_eq!(q("SELECT COUNT(*) FROM task_dependencies x JOIN tasks a ON a.id = x.task_id JOIN tasks b ON b.id = x.depends_on_id WHERE a.company_id = ?1 AND b.company_id = ?1").await, 1);
    assert_eq!(q("SELECT COUNT(*) FROM task_status_history h JOIN tasks t ON t.id = h.task_id WHERE h.company_id = ?1 AND t.company_id = ?1").await, 3);
    assert_eq!(q("SELECT COUNT(*) FROM memories m WHERE m.scope_level = 'company' AND m.scope_id = ?1 AND m.content = 'remembered about ' || ?1").await, 1);
    assert_eq!(q("SELECT COUNT(*) FROM memories m JOIN employees e ON e.id = m.scope_id WHERE m.scope_level = 'employee' AND e.company_id = ?1").await, 1);
    assert_eq!(q("SELECT COUNT(*) FROM comms_members cm JOIN comms_channels c ON c.id = cm.channel_id JOIN employees e ON cm.participant = 'employee:' || e.id WHERE c.company_id = ?1 AND e.company_id = ?1").await, 2);
    assert_eq!(q("SELECT COUNT(*) FROM comms_messages m JOIN comms_channels c ON c.id = m.channel_id JOIN tasks t ON json_extract(m.refs, '$.tasks[0]') = t.id WHERE c.company_id = ?1 AND t.company_id = ?1").await, 3);
    assert_eq!(q("SELECT COUNT(*) FROM tasks t WHERE t.company_id = ?1 AND t.description = 'see task ' || (SELECT id FROM tasks WHERE company_id = ?1 AND title = 'Task 0') || ' for context'").await, 3);
    assert!(check(&db).await.is_ok());

    // A second import of the same bundle is again a separate company, under a chosen name.
    let options = ImportOptions {
        new_name: Some("  Acme West ".into()),
        ..Default::default()
    };
    let second = service
        .import_company(&bundle_path, &options, &Control::new())
        .await
        .unwrap();
    assert_eq!(second.company_name, "Acme West");
    assert!(second.company_id != imported.company_id && second.company_id != acme.id);
    assert_eq!(count(db.pool(), "SELECT COUNT(*) FROM tasks").await, 3 * 4);

    // Into a different, empty installation the name is kept.
    let elsewhere = Env::new();
    let db2 = elsewhere.open_db().await;
    let moved = elsewhere
        .service(&db2)
        .import_company(&bundle_path, &ImportOptions::default(), &Control::new())
        .await
        .unwrap();
    assert_eq!(moved.company_name, "Acme");
    assert_eq!(count(db2.pool(), "SELECT COUNT(*) FROM companies").await, 1);
    assert_eq!(
        count(db2.pool(), "SELECT COUNT(*) FROM comms_messages").await,
        3
    );
    assert!(check(&db2).await.is_ok());

    let kinds: Vec<String> = service
        .log(50)
        .await
        .unwrap()
        .into_iter()
        .map(|l| l.kind)
        .collect();
    assert!(
        kinds.contains(&"export_completed".to_string())
            && kinds.contains(&"import_completed".to_string()),
        "{kinds:?}"
    );
    db.close().await;
    db2.close().await;
}

async fn check(db: &aai_storage::Db) -> aai_backup::DatabaseCheck {
    let integrity: Vec<(String,)> = sqlx::query_as("PRAGMA integrity_check")
        .fetch_all(db.pool())
        .await
        .unwrap();
    let fk = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(db.pool())
        .await
        .unwrap();
    aai_backup::DatabaseCheck {
        integrity_errors: integrity
            .into_iter()
            .map(|r| r.0)
            .filter(|m| m != "ok")
            .collect(),
        foreign_key_violations: fk.len() as u64,
        foreign_key_samples: Vec::new(),
    }
}

#[tokio::test]
async fn an_invalid_bundle_changes_nothing() {
    let env = Env::new();
    let db = env.open_db().await;
    let acme = seed_company(db.pool(), "Acme").await;
    let victim = seed_company(db.pool(), "Victim").await;
    let service = env.service(&db);
    let dir = env.dir.path().join("bundles");
    std::fs::create_dir_all(&dir).unwrap();
    let good_path = dir.join("good.json");
    service
        .export_company(&acme.id, &good_path, &Control::new())
        .await
        .unwrap();
    let good = read_json(&good_path);
    let before = dump(db.pool(), BACKUP_TABLES).await;

    type Edit = Box<dyn Fn(&mut Value)>;
    let victim_task = victim.tasks[0].clone();
    let victim_employee = victim.employees[0].clone();
    let victim_id = victim.id.clone();
    let victim_id2 = victim.id.clone();
    let victim_channel = victim.channel.clone();
    let cases: Vec<(&str, Edit, &str)> = vec![
        (
            "wrong format",
            Box::new(|b| b["format"] = json!("something.else")),
            "unknown format",
        ),
        (
            "newer version",
            Box::new(|b| b["version"] = json!(COMPANY_EXPORT_VERSION + 1)),
            "not supported",
        ),
        (
            "version zero",
            Box::new(|b| b["version"] = json!(0)),
            "not supported",
        ),
        (
            "no company",
            Box::new(|b| b["tables"]["companies"] = json!([])),
            "exactly one company",
        ),
        (
            "two companies",
            Box::new(|b| {
                let mut second = b["tables"]["companies"][0].clone();
                second["id"] = json!(new_id());
                b["tables"]["companies"]
                    .as_array_mut()
                    .unwrap()
                    .push(second);
            }),
            "exactly one company",
        ),
        (
            "company id mismatch",
            Box::new(|b| b["company_id"] = json!(new_id())),
            "does not match company_id",
        ),
        (
            "unknown table",
            Box::new(|b| {
                b["tables"]["provider_accounts"] = json!([{"id": new_id(), "secret_ref": "x"}])
            }),
            "not part of the bundle format",
        ),
        (
            "table outside the format that exists",
            Box::new(|b| {
                b["tables"]["settings"] = json!([{"key": "backup.schedule", "value": "{}"}])
            }),
            "not part of the bundle format",
        ),
        (
            "unknown column",
            Box::new(|b| b["tables"]["tasks"][0]["no_such_column"] = json!("x")),
            "no_such_column",
        ),
        (
            "sql in a column name",
            Box::new(|b| {
                b["tables"]["tasks"][0]["title) VALUES (1); DROP TABLE companies; --"] = json!("x")
            }),
            "DROP TABLE",
        ),
        (
            "row is not an object",
            Box::new(|b| b["tables"]["tasks"][1] = json!(["not", "a", "row"])),
            "tasks[1]",
        ),
        (
            "nested value",
            Box::new(|b| b["tables"]["tasks"][0]["title"] = json!({"nested": true})),
            "tasks[0]",
        ),
        (
            "missing required value",
            Box::new(|b| b["tables"]["employees"][1]["name"] = Value::Null),
            "employees[1]",
        ),
        (
            "id is not a uuid",
            Box::new(|b| b["tables"]["projects"][0]["id"] = json!("../../etc/passwd")),
            "not a UUID",
        ),
        (
            "duplicate id",
            Box::new(|b| {
                let first = b["tables"]["tasks"][0]["id"].clone();
                b["tables"]["tasks"][1]["id"] = first;
            }),
            "duplicate id",
        ),
        // Attempts to attach rows to, or reach into, a company that already exists here.
        (
            "task for an existing company",
            Box::new(move |b| b["tables"]["tasks"][0]["company_id"] = json!(victim_id)),
            "tasks[0]",
        ),
        (
            "department for an existing company",
            Box::new(move |b| b["tables"]["departments"][0]["company_id"] = json!(victim_id2)),
            "departments[0]",
        ),
        (
            "parent task outside the bundle",
            Box::new(move |b| b["tables"]["tasks"][0]["parent_id"] = json!(victim_task)),
            "tasks[0]",
        ),
        (
            "manager outside the bundle",
            Box::new(move |b| b["tables"]["employees"][2]["manager_id"] = json!(victim_employee)),
            "employees[2]",
        ),
        (
            "message into an existing channel",
            Box::new(move |b| {
                b["tables"]["comms_messages"][0]["channel_id"] = json!(victim_channel)
            }),
            "comms_messages[0]",
        ),
        (
            "dependency on a task that is not there",
            Box::new(|b| b["tables"]["task_dependencies"][0]["depends_on_id"] = json!(new_id())),
            "task_dependencies[0]",
        ),
        (
            "memory scoped outside the bundle",
            Box::new(|b| b["tables"]["memories"][0]["scope_id"] = json!(new_id())),
            "memories[0]",
        ),
        // Passes validation, rejected by the database half-way through the insert.
        (
            "duplicate department name",
            Box::new(|b| {
                let name = b["tables"]["departments"][0]["name"].clone();
                b["tables"]["departments"][1]["name"] = name;
            }),
            "rejected by the database",
        ),
        (
            "duplicate membership, in one of the last tables",
            Box::new(|b| {
                let first = b["tables"]["comms_members"][0].clone();
                b["tables"]["comms_members"]
                    .as_array_mut()
                    .unwrap()
                    .push(first);
            }),
            "rejected by the database",
        ),
    ];

    for (i, (name, edit, expected)) in cases.iter().enumerate() {
        let mut bundle = good.clone();
        edit(&mut bundle);
        let path = write_bundle(&dir, &format!("bad-{i}.json"), &bundle);
        let result = service
            .import_company(&path, &ImportOptions::default(), &Control::new())
            .await;
        match &result {
            Err(BackupError::ImportInvalid(problems)) => {
                assert!(
                    problems.iter().any(|p| p.contains(expected)),
                    "{name}: expected a problem mentioning {expected:?}, got {problems:?}"
                )
            }
            other => panic!("{name}: expected ImportInvalid, got {other:?}"),
        }
        assert_eq!(
            dump(db.pool(), BACKUP_TABLES).await,
            before,
            "{name}: nothing may change"
        );
    }

    // Not JSON at all, truncated, too large, cancelled, empty name.
    std::fs::write(dir.join("garbage.json"), b"PK\x03\x04 not json").unwrap();
    assert!(matches!(
        service
            .import_company(
                &dir.join("garbage.json"),
                &ImportOptions::default(),
                &Control::new()
            )
            .await,
        Err(BackupError::ImportInvalid(_))
    ));
    let bytes = std::fs::read(&good_path).unwrap();
    std::fs::write(dir.join("truncated.json"), &bytes[..bytes.len() / 2]).unwrap();
    assert!(matches!(
        service
            .import_company(
                &dir.join("truncated.json"),
                &ImportOptions::default(),
                &Control::new()
            )
            .await,
        Err(BackupError::ImportInvalid(_))
    ));
    let tiny = ImportOptions {
        max_bundle_bytes: 100,
        ..Default::default()
    };
    assert!(matches!(
        service
            .import_company(&good_path, &tiny, &Control::new())
            .await,
        Err(BackupError::LimitExceeded(_))
    ));
    let cancel = aai_backup::CancelFlag::new();
    cancel.cancel();
    assert!(matches!(
        service
            .import_company(
                &good_path,
                &ImportOptions::default(),
                &Control::new().with_cancel(cancel)
            )
            .await,
        Err(BackupError::Cancelled)
    ));
    let unnamed = ImportOptions {
        new_name: Some("   ".into()),
        ..Default::default()
    };
    assert!(matches!(
        service
            .import_company(&good_path, &unnamed, &Control::new())
            .await,
        Err(BackupError::Invalid(_))
    ));
    assert!(
        service
            .import_company(
                &dir.join("missing.json"),
                &ImportOptions::default(),
                &Control::new()
            )
            .await
            .is_err()
    );
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, before);
    assert!(
        service
            .log(100)
            .await
            .unwrap()
            .iter()
            .any(|l| l.kind == "import_failed")
    );

    // After all of that the good bundle still imports.
    service
        .import_company(&good_path, &ImportOptions::default(), &Control::new())
        .await
        .unwrap();
    assert_eq!(count(db.pool(), "SELECT COUNT(*) FROM companies").await, 3);
    db.close().await;
}

#[tokio::test]
async fn tasks_and_events_export_as_csv_and_json() {
    let env = Env::new();
    let db = env.open_db().await;
    let acme = seed_company(db.pool(), "Acme").await;
    seed_company(db.pool(), "Other Co").await;
    sqlx::query("UPDATE tasks SET title = ?, description = ? WHERE id = ?")
        .bind("=HYPERLINK(\"http://evil\")")
        .bind("line one\nline \"two\", with comma; zażółć")
        .bind(&acme.tasks[0])
        .execute(db.pool())
        .await
        .unwrap();
    for (i, (kind, at)) in [
        ("company_created", "2026-01-01T10:00:00.000000Z"),
        ("task_created", "2026-01-02T10:00:00.000000Z"),
        ("task_created", "2026-01-03T10:00:00.000000Z"),
        ("some_future_kind", "2026-01-04T10:00:00.000000Z"),
    ]
    .iter()
    .enumerate()
    {
        sqlx::query("INSERT INTO events (id, kind, at, summary, payload) VALUES (?, ?, ?, ?, ?)")
            .bind(new_id())
            .bind(kind)
            .bind(at)
            .bind(format!("event {i}"))
            .bind(format!(r#"{{"n":{i}}}"#))
            .execute(db.pool())
            .await
            .unwrap();
    }
    let service = env.service(&db);
    let out = env.dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let before = dump(db.pool(), BACKUP_TABLES).await;

    // Tasks, JSON: exact values, with names resolved for people.
    let report = service
        .export_tasks(
            Some(&acme.id),
            TabularFormat::Json,
            &out.join("tasks.json"),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.rows, 3);
    assert_eq!(
        report.size_bytes,
        std::fs::metadata(&report.path).unwrap().len()
    );
    let tasks = read_json(&out.join("tasks.json"));
    let tasks = tasks.as_array().unwrap();
    assert_eq!(tasks.len(), 3);
    let first = tasks
        .iter()
        .find(|t| t["id"] == acme.tasks[0].as_str())
        .unwrap();
    assert_eq!(first["title"], "=HYPERLINK(\"http://evil\")");
    assert_eq!(
        first["description"],
        "line one\nline \"two\", with comma; zażółć"
    );
    assert_eq!(first["company"], "Acme");
    assert_eq!(first["project"], "Launch");
    assert_eq!(first["department"], "Dept 0");
    assert_eq!(first["assignee"], "Employee 0");
    assert_eq!(first["parent_id"], Value::Null);
    assert_eq!(first["status"], "todo");
    // All companies.
    assert_eq!(
        service
            .export_tasks(
                None,
                TabularFormat::Json,
                &out.join("all-tasks.json"),
                &Control::new()
            )
            .await
            .unwrap()
            .rows,
        6
    );

    // Tasks, CSV: BOM, header, CRLF, quoting that survives a real CSV parser, formulas neutralised.
    let report = service
        .export_tasks(
            Some(&acme.id),
            TabularFormat::Csv,
            &out.join("tasks.csv"),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.rows, 3);
    let bytes = std::fs::read(out.join("tasks.csv")).unwrap();
    assert_eq!(&bytes[..3], b"\xEF\xBB\xBF");
    let text = std::str::from_utf8(&bytes[3..]).unwrap();
    let records = parse_csv(text);
    assert_eq!(records.len(), 4, "header and three tasks");
    assert_eq!(records[0][..3], ["id", "company_id", "company"]);
    assert!(records.iter().all(|r| r.len() == records[0].len()));
    let column = |name: &str| records[0].iter().position(|c| c == name).unwrap();
    let row = records.iter().find(|r| r[0] == acme.tasks[0]).unwrap();
    assert_eq!(row[column("title")], "'=HYPERLINK(\"http://evil\")");
    assert_eq!(
        row[column("description")],
        "line one\nline \"two\", with comma; zażółć"
    );
    assert_eq!(row[column("parent_id")], "");
    assert_eq!(row[column("assignee")], "Employee 0");

    // Events: everything, oldest first, including a kind this build does not know.
    let report = service
        .export_events(
            &EventExportFilter::default(),
            TabularFormat::Json,
            &out.join("events.json"),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.rows, 4);
    let events = read_json(&out.join("events.json"));
    let summaries: Vec<&str> = events
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["summary"].as_str().unwrap())
        .collect();
    assert_eq!(summaries, ["event 0", "event 1", "event 2", "event 3"]);
    assert_eq!(events[3]["kind"], "some_future_kind");
    assert_eq!(events[1]["payload"], r#"{"n":1}"#);
    // Filtered by kind and time (start inclusive, end exclusive).
    let filter = EventExportFilter {
        from: Some("2026-01-02T10:00:00Z".parse().unwrap()),
        until: Some("2026-01-03T10:00:00Z".parse().unwrap()),
        kinds: vec!["task_created".into()],
    };
    let report = service
        .export_events(
            &filter,
            TabularFormat::Csv,
            &out.join("events.csv"),
            &Control::new(),
        )
        .await
        .unwrap();
    assert_eq!(report.rows, 1);
    let bytes = std::fs::read(out.join("events.csv")).unwrap();
    let records = parse_csv(std::str::from_utf8(&bytes[3..]).unwrap());
    assert_eq!(records[0], ["id", "at", "kind", "summary", "payload"]);
    assert_eq!(records.len(), 2);
    assert_eq!(records[1][3], "event 1");
    assert_eq!(records[1][4], r#"{"n":1}"#);

    // Never overwrites; a cancelled export leaves no file; exporting changes no data.
    assert!(
        service
            .export_tasks(
                None,
                TabularFormat::Csv,
                &out.join("tasks.csv"),
                &Control::new()
            )
            .await
            .is_err()
    );
    let cancel = aai_backup::CancelFlag::new();
    cancel.cancel();
    let cancelled = service
        .export_events(
            &EventExportFilter::default(),
            TabularFormat::Csv,
            &out.join("cancelled.csv"),
            &Control::new().with_cancel(cancel),
        )
        .await;
    assert!(
        matches!(cancelled, Err(BackupError::Cancelled)),
        "{cancelled:?}"
    );
    let left: BTreeMap<String, u64> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap())
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                e.metadata().unwrap().len(),
            )
        })
        .collect();
    assert_eq!(
        left.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "all-tasks.json",
            "events.csv",
            "events.json",
            "tasks.csv",
            "tasks.json"
        ]
    );
    assert_eq!(dump(db.pool(), BACKUP_TABLES).await, before);
    db.close().await;
}

/// A small, strict RFC 4180 reader (the test's own, independent of the writer).
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut cell = String::new();
    let mut chars = text.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    cell.push('"');
                }
                '"' => quoted = false,
                other => cell.push(other),
            }
        } else {
            match c {
                '"' => {
                    assert!(cell.is_empty(), "a quote may only open a cell");
                    quoted = true;
                }
                ',' => record.push(std::mem::take(&mut cell)),
                '\r' => {
                    assert_eq!(chars.next(), Some('\n'), "records end with CRLF");
                    record.push(std::mem::take(&mut cell));
                    records.push(std::mem::take(&mut record));
                }
                '\n' => panic!("bare line feed outside quotes"),
                other => cell.push(other),
            }
        }
    }
    assert!(
        !quoted && cell.is_empty() && record.is_empty(),
        "the file ends with a complete record"
    );
    records
}

/// Which package an employee was hired from limits their network access. A
/// bundle carries it; one that does not say must not lift it.
#[tokio::test]
async fn the_package_an_employee_came_from_is_kept_or_the_network_is_closed() {
    let env = Env::new();
    let db = env.open_db().await;
    let acme = seed_company(db.pool(), "Acme").await;
    sqlx::query("INSERT INTO employee_package_origins (employee_id, package_id, package_version, content_path, content_hash, hired_at) VALUES (?, 'acme.agents', '1.0.0', 'agents/a.json', 'ab12', ?)")
        .bind(&acme.employees[0]).bind(T).execute(db.pool()).await.unwrap();
    let service = env.service(&db);
    let path = env.dir.path().join("acme.json");
    service
        .export_company(&acme.id, &path, &Control::new())
        .await
        .unwrap();
    let origins = |company: String| {
        let pool = db.pool().clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT package_id FROM employee_package_origins o \
                 JOIN employees e ON e.id = o.employee_id WHERE e.company_id = ?",
            )
            .bind(company)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };

    let kept = service
        .import_company(&path, &ImportOptions::default(), &Control::new())
        .await
        .unwrap();
    assert_eq!(origins(kept.company_id).await, vec!["acme.agents"]);
    assert!(kept.warnings.iter().all(|w| !w.contains("website")));

    // The file says it for every employee, "no package" included.
    let bundle = read_json(&path);
    let rows = bundle["tables"]["employee_package_origins"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(rows.len(), acme.employees.len());
    for e in &acme.employees[1..] {
        let row = rows
            .iter()
            .find(|r| r["employee_id"] == e.as_str())
            .unwrap();
        assert_eq!(row["package_id"], aai_backup::export::NO_PACKAGE);
    }

    // One employee's row cut out: that one gets the stricter limit, by name.
    let cut_one = &acme.employees[1];
    let name = bundle["tables"]["employees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == cut_one.as_str())
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_string();
    let mut one_less = bundle.clone();
    one_less["tables"]["employee_package_origins"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["employee_id"] != cut_one.as_str());
    let one_less = write_bundle(env.dir.path(), "one-less.json", &one_less);
    let partly = service
        .import_company(&one_less, &ImportOptions::default(), &Control::new())
        .await
        .unwrap();
    let mut got = origins(partly.company_id).await;
    got.sort();
    assert_eq!(
        got,
        vec!["acme.agents", aai_backup::export::UNKNOWN_PACKAGE]
    );
    assert!(
        partly
            .warnings
            .iter()
            .any(|w| w.contains("any website") && w.ends_with(&name)),
        "{:?}",
        partly.warnings
    );

    // From before the table was carried, or with it cut out.
    let mut bundle = read_json(&path);
    bundle["tables"]
        .as_object_mut()
        .unwrap()
        .remove("employee_package_origins")
        .unwrap();
    let cut = write_bundle(env.dir.path(), "cut.json", &bundle);
    let closed = service
        .import_company(&cut, &ImportOptions::default(), &Control::new())
        .await
        .unwrap();
    assert_eq!(
        origins(closed.company_id).await,
        vec![aai_backup::export::UNKNOWN_PACKAGE; acme.employees.len()]
    );
    assert!(closed.warnings.iter().any(|w| w.contains("any website")));
    db.close().await;
}
