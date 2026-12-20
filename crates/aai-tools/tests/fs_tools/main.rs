//! Behaviour of the built-in file tools, exercised through the gatekeeper.

#[path = "../common/mod.rs"]
mod common;

mod changing;
mod reading;

use aai_tools::{ToolResult, ToolStatus, perm};
use common::{Fixture, make_dir_link};
use serde_json::{Value, json};

const ALL_FS: &[&str] = &[
    perm::FS_READ,
    perm::FS_LIST,
    perm::FS_SEARCH,
    perm::FS_WRITE,
    perm::FS_EDIT,
    perm::FS_DELETE,
    perm::FS_MOVE,
];

async fn call(f: &Fixture, tool: &str, args: Value) -> ToolResult {
    f.registry.invoke(&f.open_ctx(ALL_FS), tool, args).await
}

/// A destructive call (deleting a folder tree) always waits for a person,
/// even under the open policy: approve it, then run it.
async fn call_approved(f: &Fixture, tool: &str, args: Value) -> ToolResult {
    let ctx = f.open_ctx(ALL_FS);
    let held = f.registry.invoke(&ctx, tool, args).await;
    assert_eq!(held.status, ToolStatus::ApprovalPending, "{held:?}");
    let id = held.approval_id.expect("an approval request");
    f.registry
        .approvals()
        .approve(id, "owner", None)
        .await
        .unwrap();
    f.registry.invoke_approved(&ctx, id).await
}

fn error_of(r: &ToolResult) -> (&str, &str) {
    let e = r
        .error
        .as_ref()
        .unwrap_or_else(|| panic!("expected an error, got {r:?}"));
    (e.code.as_str(), e.message.as_str())
}
