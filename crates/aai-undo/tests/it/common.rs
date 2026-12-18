use aai_core::id::{EmployeeId, RunId};
use aai_security::{Actor, MemoryKeyProvider, SecurityService};
use aai_storage::Db;
use aai_undo::{Undo, UndoConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct World {
    pub db: Db,
    pub undo: Undo,
    pub owner: Actor,
    pub ws: tempfile::TempDir,
    pub data: tempfile::TempDir,
    pub outside: tempfile::TempDir,
}

impl World {
    pub fn path(&self, rel: &str) -> PathBuf {
        self.ws.path().join(rel)
    }

    pub fn store_dir(&self) -> PathBuf {
        self.data.path().join("snapshots")
    }

    /// What a write tool does: snapshot, write, record.
    pub async fn tool_write(&self, run: RunId, emp: EmployeeId, rel: &str, content: &[u8]) {
        let p = self.path(rel);
        self.undo.snapshot_before_write(run, emp, &p).await.unwrap();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, content).unwrap();
        self.undo.record_after_write(run, &p).await.unwrap();
    }

    /// What a delete tool does.
    pub async fn tool_delete(&self, run: RunId, emp: EmployeeId, rel: &str) {
        let p = self.path(rel);
        self.undo.snapshot_before_write(run, emp, &p).await.unwrap();
        std::fs::remove_file(&p).unwrap();
        self.undo.record_after_write(run, &p).await.unwrap();
    }

    pub fn read(&self, rel: &str) -> Option<Vec<u8>> {
        match std::fs::read(self.path(rel)) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => panic!("reading {rel}: {e}"),
        }
    }

    /// Number of blob files in the store.
    pub fn blob_files(&self) -> usize {
        let mut n = 0;
        for shard in std::fs::read_dir(self.store_dir()).unwrap() {
            let shard = shard.unwrap().path();
            n += std::fs::read_dir(&shard).unwrap().count();
        }
        n
    }
}

pub async fn world() -> World {
    world_with(aai_undo::DEFAULT_MAX_FILE_BYTES).await
}

pub async fn world_with(max_file_bytes: u64) -> World {
    let db = Db::open_in_memory().await.unwrap();
    let ws = tempfile::tempdir().unwrap();
    let data = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let mut config = UndoConfig::new(data.path().join("snapshots"), vec![ws.path().to_path_buf()]);
    config.max_file_bytes = max_file_bytes;
    let undo = Undo::new(&db, config).unwrap();
    let security = SecurityService::new(
        db.clone(),
        aai_core::EventBus::default(),
        Arc::new(MemoryKeyProvider::new()),
    );
    let authority = security.take_session_authority().unwrap();
    authority.bootstrap_owner("Owner", None).await.unwrap();
    let owner = authority.start_unlocked_session().await.unwrap().0.actor();
    World {
        db,
        undo,
        owner,
        ws,
        data,
        outside,
    }
}

/// A directory link (a junction on Windows, which needs no privilege).
pub fn dir_link(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}
