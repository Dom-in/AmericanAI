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

fn error_of(r: &ToolResult) -> (&str, &str) {
    let e = r
        .error
        .as_ref()
        .unwrap_or_else(|| panic!("expected an error, got {r:?}"));
    (e.code.as_str(), e.message.as_str())
}
