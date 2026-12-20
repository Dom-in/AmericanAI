//! The file library, through the application: what real runs write shows up
//! with its employee and task, one entry per file; filters and pages; files
//! that were put back, deleted or moved; the company boundary for reading
//! both the list and a file; and what a preview refuses to open.

use aai_app::AppCore;
use aai_app::file_library::{
    FileLibraryPage, FileLibraryQuery, FilePreview, FileType, OnDisk, PREVIEW_MAX_BYTES,
};
use aai_core::CoreError;
use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_gateway::*;
use aai_org::{NewCompany, NewEmployee, RoleKind};
use aai_security::{
    Actor, CompanyScope, NewCredential, NewUser, Role as UserRole, Secret, SessionAuthority,
};
use aai_storage::sqlx;
use aai_tasks::{NewTask, TaskStatus};
use aai_undo::RestoreOptions;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(20);

struct World {
    core: AppCore,
    authority: SessionAuthority,
    company: CompanyId,
    other: CompanyId,
    owner: Actor,
    mock: MockProvider,
    dir: tempfile::TempDir,
}

/// One finished run and whose it was.
#[derive(Clone, Copy)]
struct Made {
    company: CompanyId,
    employee: EmployeeId,
    task: TaskId,
    run: RunId,
}

fn password(name: &str) -> String {
    format!("{name}-long-Passw0rd")
}

async fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let core = AppCore::open_in_memory_at(dir.path()).await.unwrap();
    let mut companies = Vec::new();
    for name in ["Studio", "Elsewhere"] {
        let c = core.org.create_company(NewCompany::named(name)).await;
        companies.push(c.unwrap().id);
    }
    let authority = core.security.take_session_authority().unwrap();
    let boot = authority
        .bootstrap_owner("Owner", Some(NewCredential::password(password("Owner"))))
        .await
        .unwrap();
    let owner = authority
        .login(boot.owner.id, &Secret::new(password("Owner")))
        .await
        .unwrap()
        .0
        .actor();
    let mock = MockProvider::new(&["m"]);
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
    core.gateway
        .install_provider(acc.id, Arc::new(mock.clone()));
    core.gateway.discover_models(acc.id).await.unwrap();
    World {
        core,
        authority,
        company: companies[0],
        other: companies[1],
        owner,
        mock,
        dir,
    }
}

impl World {
    async fn viewer_of(&self, name: &str, company: CompanyId) -> Actor {
        let user = self
            .core
            .security
            .create_user(
                &self.owner,
                NewUser {
                    display_name: name.into(),
                    role: UserRole::Viewer,
                    scope: CompanyScope::only([company]),
                    credential: NewCredential::password(password(name)),
                },
            )
            .await
            .unwrap();
        self.authority
            .login(user.id, &Secret::new(password(name)))
            .await
            .unwrap()
            .0
            .actor()
    }

    async fn employee(&self, company: CompanyId, name: &str) -> EmployeeId {
        let mut e = NewEmployee::new(company, name, "Writer", RoleKind::Specialist);
        e.profile.tool_permissions = vec!["fs.read".into(), "fs.write".into()];
        self.core.org.hire_employee(e).await.unwrap().id
    }

    /// A real run in which `who` writes the files with the file tool.
    async fn run(
        &self,
        company: CompanyId,
        who: EmployeeId,
        title: &str,
        files: &[(&str, &str)],
    ) -> Made {
        for (i, (path, content)) in files.iter().enumerate() {
            self.mock.push(write(&format!("c{i}"), path, content));
        }
        self.mock.push(MockStep::Text("Done.".into()));
        let mut new = NewTask::new(company, title);
        new.status = Some(TaskStatus::Ready);
        let t = self.core.owner_tasks().create_task(new).await.unwrap();
        self.core.owner_tasks().assign(t.id, who).await.unwrap();
        self.core.start_task_work(t.id).await.unwrap();
        assert!(self.core.wait_for_idle(WAIT).await, "work did not settle");
        Made {
            company,
            employee: who,
            task: t.id,
            run: self.core.task_view(t.id).await.unwrap().runs[0].id,
        }
    }

    fn path(&self, company: CompanyId, rel: &str) -> PathBuf {
        self.dir.path().join(company.to_string()).join(rel)
    }

    /// What the file tools do around a write, for files a test needs but a
    /// model would not write (binary, large, many).
    async fn write(&self, by: Made, rel: &str, bytes: &[u8]) {
        let path = self.path(by.company, rel);
        let undo = &self.core.undo;
        undo.snapshot_before_write(by.run, by.employee, &path)
            .await
            .unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, bytes).unwrap();
        undo.record_after_write(by.run, &path).await.unwrap();
    }

    async fn list(&self, q: FileLibraryQuery) -> FileLibraryPage {
        self.core.file_library(&self.owner, q).await.unwrap()
    }

    async fn paths(&self, q: FileLibraryQuery) -> Vec<String> {
        self.list(q)
            .await
            .files
            .into_iter()
            .map(|f| f.path)
            .collect()
    }

    async fn id(&self, company: CompanyId, path: &str) -> i64 {
        let page = self.list(FileLibraryQuery::company(company)).await;
        page.files.iter().find(|f| f.path == path).unwrap().id
    }

    async fn preview(&self, company: CompanyId, path: &str) -> FilePreview {
        let id = self.id(company, path).await;
        self.core
            .file_library_preview(&self.owner, company, id)
            .await
            .unwrap()
    }
}

fn write(id: &str, path: &str, content: &str) -> MockStep {
    MockStep::Respond(ChatResponse {
        model: "m".into(),
        message: Message {
            role: Role::Assistant,
            content: vec![ContentPart::ToolCall {
                id: id.into(),
                name: "fs_write".into(),
                arguments: json!({"path": path, "content": content}),
            }],
        },
        stop_reason: StopReason::ToolUse,
        usage: Usage {
            input_tokens: Some(1),
            output_tokens: Some(1),
            ..Default::default()
        },
    })
}

/// A folder link, the kind that needs no special rights on Windows.
fn link_folder(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[tokio::test]
async fn files_from_runs_are_listed_once_with_who_made_them_and_for_what() {
    let w = world().await;
    let ada = w.employee(w.company, "Ada").await;
    let bo = w.employee(w.company, "Bo").await;
    let first = w
        .run(
            w.company,
            ada,
            "Write the report",
            &[("reports/q3.md", "one\n"), ("data/q3.csv", "a,b\n")],
        )
        .await;
    let second = w
        .run(
            w.company,
            bo,
            "Fix the report",
            &[("reports/q3.md", "two\n")],
        )
        .await;

    let all = FileLibraryQuery::company(w.company);
    let page = w.list(all.clone()).await;
    assert_eq!(page.next, None);
    let got: Vec<_> = page
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.created, f.run_id))
        .collect();
    assert_eq!(
        got,
        [
            ("reports/q3.md", false, second.run),
            ("data/q3.csv", true, first.run)
        ],
        "one entry per file, the latest run first"
    );
    let report = &page.files[0];
    assert_eq!(report.name, "q3.md");
    assert_eq!(report.file_type, FileType::Document);
    assert_eq!(report.employee_name.as_deref(), Some("Bo"));
    assert_eq!(report.task_id, Some(second.task));
    assert_eq!(report.task_title.as_deref(), Some("Fix the report"));
    match &report.on_disk {
        OnDisk::Present {
            size, full_path, ..
        } => {
            assert_eq!(*size, 4);
            assert_eq!(std::fs::read_to_string(full_path).unwrap(), "two\n");
        }
        other => panic!("{other:?}"),
    }

    // Ada's own work still shows her run of the file Bo changed later.
    let hers = w
        .list(FileLibraryQuery {
            employee: Some(ada),
            ..all.clone()
        })
        .await;
    assert_eq!(hers.files.len(), 2);
    assert!(hers.files.iter().all(|f| f.run_id == first.run));
    let of_task = |task| FileLibraryQuery {
        task: Some(task),
        ..all.clone()
    };
    assert_eq!(w.paths(of_task(second.task)).await, ["reports/q3.md"]);
    let both = FileLibraryQuery {
        employee: Some(bo),
        ..of_task(first.task)
    };
    assert!(w.paths(both).await.is_empty());
}

#[tokio::test]
async fn search_type_and_pages_narrow_the_list() {
    let w = world().await;
    let ada = w.employee(w.company, "Ada").await;
    let run = w
        .run(w.company, ada, "Start", &[("notes/plan_a.md", "x")])
        .await;
    for rel in ["notes/planXa.md", "src/plan.rs", "LICENSE", "img/Logo.PNG"] {
        w.write(run, rel, b"x").await;
    }
    let all = FileLibraryQuery::company(w.company);
    let search = |s: &str| FileLibraryQuery {
        search: s.into(),
        ..all.clone()
    };
    assert_eq!(
        w.paths(search("PLAN notes")).await,
        ["notes/planXa.md", "notes/plan_a.md"]
    );
    assert_eq!(
        w.paths(search("plan_a")).await,
        ["notes/plan_a.md"],
        "_ is not a wildcard"
    );
    assert!(w.paths(search("' OR 1=1 --")).await.is_empty());
    let typed = |t| FileLibraryQuery {
        file_type: Some(t),
        ..all.clone()
    };
    assert_eq!(w.paths(typed(FileType::Image)).await, ["img/Logo.PNG"]);
    assert_eq!(w.paths(typed(FileType::Code)).await, ["src/plan.rs"]);
    assert_eq!(w.paths(typed(FileType::Other)).await, ["LICENSE"]);

    let mut seen = Vec::new();
    let mut before = None;
    loop {
        let page = w
            .list(FileLibraryQuery {
                limit: Some(2),
                before,
                ..all.clone()
            })
            .await;
        assert!(page.files.len() <= 2);
        seen.extend(page.files.into_iter().map(|f| f.path));
        before = page.next;
        if before.is_none() {
            break;
        }
    }
    assert_eq!(seen, w.paths(all).await);
    assert_eq!(seen.len(), 5);
}

#[tokio::test]
async fn files_put_back_moved_or_deleted_are_not_offered_as_there() {
    let w = world().await;
    let ada = w.employee(w.company, "Ada").await;
    let first = w
        .run(
            w.company,
            ada,
            "Write",
            &[("a.md", "a"), ("b.md", "b"), ("c.md", "c")],
        )
        .await;
    let second = w.run(w.company, ada, "Edit", &[("a.md", "a2")]).await;
    let all = FileLibraryQuery::company(w.company);

    // Undoing the edit brings back the entry of the run that wrote it.
    w.core
        .restore_run_files(&w.owner, second.run, RestoreOptions::default())
        .await
        .unwrap();
    let page = w.list(all.clone()).await;
    let a = page.files.iter().find(|f| f.path == "a.md").unwrap();
    assert_eq!(a.run_id, first.run);

    // A later run deletes b.md with the file tools.
    let b = w.path(w.company, "b.md");
    let undo = &w.core.undo;
    undo.snapshot_before_write(second.run, ada, &b)
        .await
        .unwrap();
    std::fs::remove_file(&b).unwrap();
    undo.record_after_write(second.run, &b).await.unwrap();
    assert_eq!(w.paths(all.clone()).await, ["c.md", "a.md"]);

    // Somebody deletes c.md outside the app: listed, and said to be gone.
    std::fs::remove_file(w.path(w.company, "c.md")).unwrap();
    let page = w.list(all.clone()).await;
    assert_eq!(page.files[0].on_disk, OnDisk::Missing);
    assert_eq!(w.preview(w.company, "c.md").await, FilePreview::Missing);

    // The list outlives the undo copies, and goes with the company.
    sqlx::query("DELETE FROM undo_runs")
        .execute(w.core.db.pool())
        .await
        .unwrap();
    assert_eq!(w.paths(all).await, ["c.md", "a.md"]);
    sqlx::query("DELETE FROM companies WHERE id = ?")
        .bind(w.company.to_string())
        .execute(w.core.db.pool())
        .await
        .unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM produced_files")
        .fetch_one(w.core.db.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn a_company_never_sees_another_companys_files() {
    let w = world().await;
    let ada = w.employee(w.company, "Ada").await;
    let eve = w.employee(w.other, "Eve").await;
    w.run(w.company, ada, "Ours", &[("ours.md", "ours")]).await;
    let theirs = w
        .run(w.other, eve, "Theirs", &[("theirs.md", "theirs")])
        .await;

    let ours = FileLibraryQuery::company(w.company);
    assert_eq!(w.paths(ours.clone()).await, ["ours.md"]);
    for q in [
        FileLibraryQuery {
            employee: Some(eve),
            ..ours.clone()
        },
        FileLibraryQuery {
            task: Some(theirs.task),
            ..ours.clone()
        },
    ] {
        assert!(w.paths(q).await.is_empty());
    }

    // Their entry cannot be read by naming our company.
    let their_id = w.id(w.other, "theirs.md").await;
    let err = w
        .core
        .file_library_preview(&w.owner, w.company, their_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::NotFound { .. }), "{err}");

    // A user limited to our company may read ours, and nothing of theirs.
    let vera = w.viewer_of("Vera", w.company).await;
    let page = w.core.file_library(&vera, ours).await.unwrap();
    assert_eq!(page.files.len(), 1);
    let read = w
        .core
        .file_library_preview(&vera, w.company, page.files[0].id)
        .await
        .unwrap();
    assert!(matches!(read, FilePreview::Text { text, .. } if text == "ours"));
    let err = w
        .core
        .file_library(&vera, FileLibraryQuery::company(w.other))
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
    let err = w
        .core
        .file_library_preview(&vera, w.other, their_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::PermissionDenied(_)), "{err}");
}

#[tokio::test]
async fn a_preview_shows_text_only_and_stays_in_the_companys_folder() {
    let w = world().await;
    let ada = w.employee(w.company, "Ada").await;
    let run = w
        .run(w.company, ada, "Write", &[("a.md", "# Zażółć\n")])
        .await;
    assert_eq!(
        w.preview(w.company, "a.md").await,
        FilePreview::Text {
            text: "# Zażółć\n".into(),
            truncated: false,
            size: "# Zażółć\n".len() as u64,
        }
    );

    w.write(run, "logo.png", &[0x89, b'P', b'N', b'G', 0, 1])
        .await;
    assert_eq!(
        w.preview(w.company, "logo.png").await,
        FilePreview::NotText { size: 6 }
    );

    let long = vec![b'x'; PREVIEW_MAX_BYTES as usize + 10];
    w.write(run, "long.txt", &long).await;
    match w.preview(w.company, "long.txt").await {
        FilePreview::Text {
            text,
            truncated: true,
            size,
        } => {
            assert_eq!(text.len() as u64, PREVIEW_MAX_BYTES);
            assert_eq!(size, long.len() as u64);
        }
        other => panic!("{other:?}"),
    }

    w.write(run, "conf/.env", b"KEY=secret").await;
    assert_eq!(
        w.preview(w.company, "conf/.env").await,
        FilePreview::Sensitive
    );

    // The folder is swapped for a link to another company's folder.
    w.write(run, "out/x.md", b"mine").await;
    let theirs = w.path(w.other, "");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(theirs.join("x.md"), "theirs").unwrap();
    let out = w.path(w.company, "out");
    std::fs::remove_dir_all(&out).unwrap();
    link_folder(&out, &theirs);
    let page = w.list(FileLibraryQuery::company(w.company)).await;
    let x = page.files.iter().find(|f| f.path == "out/x.md").unwrap();
    assert!(
        matches!(x.on_disk, OnDisk::Unreadable { .. }),
        "{:?}",
        x.on_disk
    );
    let read = w.preview(w.company, "out/x.md").await;
    assert!(matches!(read, FilePreview::Unreadable { .. }), "{read:?}");
}

/// The migration lists what was recorded before it: its backfill, run again
/// on the same records, gives what the triggers gave.
#[tokio::test]
async fn the_backfill_agrees_with_the_triggers() {
    let w = world().await;
    let ada = w.employee(w.company, "Ada").await;
    w.run(w.company, ada, "Write", &[("a.md", "a"), ("b.md", "b")])
        .await;
    let second = w.run(w.company, ada, "Edit", &[("a.md", "a2")]).await;
    w.core
        .restore_run_files(&w.owner, second.run, RestoreOptions::default())
        .await
        .unwrap();
    let pool = w.core.db.pool();
    let rows = || async {
        sqlx::query_as::<_, (String, String, Option<String>, String, bool, String, String)>(
            "SELECT company_id, run_id, task_id, path, created, state, at
             FROM produced_files ORDER BY run_id, path",
        )
        .fetch_all(pool)
        .await
        .unwrap()
    };
    let by_triggers = rows().await;
    assert_eq!(by_triggers.len(), 3);
    sqlx::query("DELETE FROM produced_files")
        .execute(pool)
        .await
        .unwrap();
    let sql = include_str!("../../aai-storage/migrations/0096_produced_files.sql");
    let from = sql.find("INSERT OR IGNORE").unwrap();
    let backfill = &sql[from..from + sql[from..].find(';').unwrap()];
    sqlx::query(sqlx::AssertSqlSafe(backfill))
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(rows().await, by_triggers);
}
