use aai_git::RepositoryId;
use aai_projectkit::{
    BuildGate, BuildSettings, DiskSpace, KitResult, ProjectKitError, SystemDiskSpace,
    ensure_test_flags,
};
use std::path::Path;
use std::time::Duration;

struct Free(u64);

impl DiskSpace for Free {
    fn available_bytes(&self, _path: &Path) -> KitResult<u64> {
        Ok(self.0)
    }
}

const GB: u64 = 1024 * 1024 * 1024;

#[tokio::test]
async fn low_disk_is_refused_with_a_clear_message() {
    let gate = BuildGate::new();
    let dir = tempfile::tempdir().unwrap();
    let err = gate
        .acquire(
            RepositoryId::new(),
            &BuildSettings::default(),
            dir.path(),
            &Free(10 * GB),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, ProjectKitError::LowDisk { need_gb: 15, .. }));
    let text = err.to_string();
    assert!(
        text.contains("10.0 GB free, at least 15 GB needed"),
        "{text}"
    );
}

#[tokio::test]
async fn at_most_n_builds_run_at_once_per_repository() {
    let gate = BuildGate::new();
    let repo = RepositoryId::new();
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared-target");
    let settings = BuildSettings {
        target_dir: Some(shared.clone()),
        ..BuildSettings::default()
    };
    let first = gate
        .acquire(repo, &settings, dir.path(), &Free(100 * GB))
        .await
        .unwrap();
    assert_eq!(
        first.env.cargo_target_dir.as_deref(),
        Some(shared.as_path())
    );
    assert_eq!(gate.running(repo).unwrap(), 1);
    let waiting = tokio::time::timeout(
        Duration::from_millis(100),
        gate.acquire(repo, &settings, dir.path(), &Free(100 * GB)),
    )
    .await;
    assert!(waiting.is_err(), "the second build waits for the first");
    // Another repository is not held up.
    gate.acquire(RepositoryId::new(), &settings, dir.path(), &Free(100 * GB))
        .await
        .unwrap();
    drop(first);
    let second = tokio::time::timeout(
        Duration::from_secs(5),
        gate.acquire(repo, &settings, dir.path(), &Free(100 * GB)),
    )
    .await;
    assert!(second.is_ok());

    let two = BuildSettings {
        max_parallel_builds: 2,
        ..settings
    };
    let a = gate
        .acquire(repo, &two, dir.path(), &Free(100 * GB))
        .await
        .unwrap();
    let b = tokio::time::timeout(
        Duration::from_secs(5),
        gate.acquire(repo, &two, dir.path(), &Free(100 * GB)),
    )
    .await;
    assert!(b.is_ok());
    drop(a);
}

#[test]
fn system_disk_space_reads_a_real_disk() {
    let dir = tempfile::tempdir().unwrap();
    let free = SystemDiskSpace
        .available_bytes(&dir.path().join("not-yet-created"))
        .unwrap();
    assert!(free > 0);
}

#[test]
fn test_flags_are_kept_and_added_only_to_cargo_test() {
    let req = vec!["--test-threads=1".to_string()];
    assert_eq!(
        ensure_test_flags("cargo test -p x", &req),
        "cargo test -p x -- --test-threads=1"
    );
    assert_eq!(
        ensure_test_flags("cargo test -p x -- --nocapture", &req),
        "cargo test -p x -- --nocapture --test-threads=1"
    );
    assert_eq!(
        ensure_test_flags("cargo test -- --test-threads=4", &req),
        "cargo test -- --test-threads=4"
    );
    assert_eq!(
        ensure_test_flags("cargo +nightly test", &req),
        "cargo +nightly test -- --test-threads=1"
    );
    assert_eq!(ensure_test_flags("cargo build", &req), "cargo build");
    assert_eq!(
        ensure_test_flags("cargo run -- test", &req),
        "cargo run -- test"
    );
}
