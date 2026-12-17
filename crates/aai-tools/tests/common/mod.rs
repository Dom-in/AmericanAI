//! Shared fixtures for the integration tests.
#![allow(dead_code)]

use aai_core::ApprovalPolicy;
use aai_core::id::{EmployeeId, RunId};
use aai_storage::Db;
use aai_tools::{
    BuiltinConfig, PermissionSet, ToolContext, ToolRegistry, Workspace, register_builtins,
};
use std::path::Path;

pub struct Fixture {
    pub db: Db,
    pub registry: ToolRegistry,
    pub dir: tempfile::TempDir,
    pub workspace: Workspace,
}

impl Fixture {
    pub async fn new() -> Self {
        let db = Db::open_in_memory()
            .await
            .expect("in-memory database with all migrations");
        let mut registry = ToolRegistry::new(db.pool().clone());
        register_builtins(&mut registry, BuiltinConfig::default())
            .expect("built-in tools register");
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        Self {
            db,
            registry,
            dir,
            workspace,
        }
    }

    /// A context for a fresh employee holding exactly these permissions.
    pub fn ctx(&self, permissions: &[&str]) -> ToolContext {
        let permissions: PermissionSet = permissions.iter().copied().collect();
        ToolContext::new(RunId::new(), EmployeeId::new(), self.workspace.clone())
            .with_permissions(permissions)
    }

    /// Same, with a policy that lets everything below Critical run, for tests about tool behaviour.
    pub fn open_ctx(&self, permissions: &[&str]) -> ToolContext {
        self.ctx(permissions)
            .with_policy(ApprovalPolicy::AllowWithinLimits)
    }

    pub fn path(&self, rel: &str) -> std::path::PathBuf {
        self.dir.path().join(rel)
    }

    pub fn write(&self, rel: &str, content: &str) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, content).unwrap();
    }

    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.path(rel)).unwrap()
    }
}

/// Directory junction on Windows (needs no privilege), symlink elsewhere.
pub fn make_dir_link(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let out = std::process::Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "mklink failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}
