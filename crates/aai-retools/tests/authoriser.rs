//! With an authoriser, every file a tool opens must be covered by it, and a
//! refused path is not looked up at all.

use aai_core::id::{CompanyId, EmployeeId, RunId, TaskId};
use aai_retools::{ReLimits, TargetAuthoriser, perm, register_re_tools_authorised};
use aai_storage::Db;
use aai_tools::{PermissionSet, ToolContext, ToolRegistry, ToolStatus, Workspace};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// One question the authoriser was asked: company, task, path.
type Asked = (Option<CompanyId>, Option<TaskId>, String);

/// Allows exactly one file, and records what it was asked.
#[derive(Default)]
struct OnlyOne {
    asked: Mutex<Vec<Asked>>,
}

#[async_trait::async_trait]
impl TargetAuthoriser for OnlyOne {
    async fn authorise(
        &self,
        company: Option<CompanyId>,
        task: Option<TaskId>,
        target: &str,
    ) -> Result<(), String> {
        self.asked
            .lock()
            .unwrap()
            .push((company, task, target.to_string()));
        if task.is_some() && target == "samples/allowed.bin" {
            Ok(())
        } else {
            Err(format!("\"{target}\" is not authorised"))
        }
    }
}

#[tokio::test]
async fn every_target_passes_the_authoriser() {
    let db = Db::open_in_memory().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("samples")).unwrap();
    std::fs::write(dir.path().join("samples/allowed.bin"), b"allowed").unwrap();
    std::fs::write(dir.path().join("samples/other.bin"), b"other").unwrap();
    let auth = Arc::new(OnlyOne::default());
    let mut registry = ToolRegistry::new(db.pool().clone());
    register_re_tools_authorised(&mut registry, &[], ReLimits::default(), auth.clone()).unwrap();

    let mut permissions = PermissionSet::default();
    permissions.grant(perm::RE_ANALYZE);
    let company = CompanyId::new();
    let task = TaskId::new();
    let mut ctx = ToolContext::new(
        RunId::new(),
        EmployeeId::new(),
        Workspace::new(dir.path()).unwrap(),
    )
    .with_permissions(permissions);
    ctx.company_id = Some(company);
    ctx.task_id = Some(task);

    let ok = registry
        .invoke(&ctx, "re.identify", json!({"path": "samples/allowed.bin"}))
        .await;
    assert_eq!(ok.status, ToolStatus::Success, "{:?}", ok.error);

    let refused = registry
        .invoke(&ctx, "re.identify", json!({"path": "samples/other.bin"}))
        .await;
    assert!(refused.is_error());
    assert!(
        refused
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("not authorised")
    );

    // A missing file is refused as unauthorised, not reported as missing.
    let missing = registry
        .invoke(&ctx, "re.hexdump", json!({"path": "samples/nope.bin"}))
        .await;
    assert!(
        missing
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("not authorised")
    );

    // re.diff checks both files.
    let diff = registry
        .invoke(
            &ctx,
            "re.diff",
            json!({"path": "samples/allowed.bin", "other": "samples/other.bin"}),
        )
        .await;
    assert!(diff.is_error());

    let asked = auth.asked.lock().unwrap();
    assert!(
        asked
            .iter()
            .all(|(c, t, _)| *c == Some(company) && *t == Some(task))
    );
    assert!(asked.iter().any(|(_, _, p)| p == "samples/other.bin"));
}
