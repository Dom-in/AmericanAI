use crate::common::{dir_link, world};
use aai_core::id::{EmployeeId, RunId};
use aai_undo::UndoError;
use std::path::Path;

fn refused(r: Result<impl std::fmt::Debug, UndoError>) -> String {
    match r {
        Err(UndoError::PathRefused { reason, .. }) => reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn relative_parent_and_outside_paths_are_refused() {
    let w = world().await;
    let (run, emp) = (RunId::new(), EmployeeId::new());
    let snap = |p: std::path::PathBuf| {
        let u = w.undo.clone();
        async move { u.snapshot_before_write(run, emp, &p).await }
    };
    assert!(refused(snap(Path::new("a.txt").to_path_buf()).await).contains("absolute"));
    // `..` is refused even when it would land back inside the root.
    let sneaky = w.path("sub").join("..").join("a.txt");
    assert!(refused(snap(sneaky).await).contains(".."));
    let escape = w.path("..").join("x.txt");
    assert!(refused(snap(escape).await).contains(".."));
    let outside = w.outside.path().join("x.txt");
    assert!(refused(snap(outside).await).contains("outside"));
    // The root itself and directories are not files.
    assert!(!refused(snap(w.ws.path().to_path_buf()).await).is_empty());
    std::fs::create_dir(w.path("dir")).unwrap();
    assert!(refused(snap(w.path("dir")).await).contains("directory"));
    // Nothing was recorded.
    assert!(w.undo.recent_runs(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_sibling_folder_sharing_the_root_prefix_is_outside() {
    let w = world().await;
    let root = w.ws.path().canonicalize().unwrap();
    let sibling = root.with_file_name(format!("{}2", root.file_name().unwrap().to_string_lossy()));
    std::fs::create_dir_all(&sibling).unwrap();
    let r = w.undo.resolve(&sibling.join("f.txt"));
    std::fs::remove_dir_all(&sibling).unwrap();
    assert!(refused(r).contains("outside"));
}

#[tokio::test]
async fn a_link_to_outside_is_refused_for_new_and_existing_files() {
    let w = world().await;
    std::fs::write(w.outside.path().join("secret.txt"), "s").unwrap();
    dir_link(&w.path("escape"), w.outside.path());
    let (run, emp) = (RunId::new(), EmployeeId::new());
    let existing = w
        .undo
        .snapshot_before_write(run, emp, &w.path("escape").join("secret.txt"))
        .await;
    assert!(refused(existing).contains("outside"));
    let new_file = w
        .undo
        .snapshot_before_write(run, emp, &w.path("escape").join("deeper").join("new.txt"))
        .await;
    assert!(refused(new_file).contains("outside"));
}

#[tokio::test]
async fn a_link_inside_the_root_resolves_to_its_target() {
    let w = world().await;
    std::fs::create_dir(w.path("real")).unwrap();
    dir_link(&w.path("alias"), &w.path("real"));
    let r = w.undo.resolve(&w.path("alias").join("f.txt")).unwrap();
    assert_eq!(r.rel, "real/f.txt");
}

#[tokio::test]
async fn new_files_in_new_folders_are_accepted_with_a_relative_name() {
    let w = world().await;
    let r = w
        .undo
        .resolve(&w.path("a").join("b").join("c.txt"))
        .unwrap();
    assert_eq!(r.rel, "a/b/c.txt");
    assert!(r.abs.starts_with(&r.root));
}

#[tokio::test]
async fn roots_must_exist() {
    let db = aai_storage::Db::open_in_memory().await.unwrap();
    let data = tempfile::tempdir().unwrap();
    let missing = data.path().join("nope");
    let r = aai_undo::Undo::new(&db, aai_undo::UndoConfig::new(data.path(), vec![missing]));
    assert!(matches!(r, Err(UndoError::Io { .. })));
}
