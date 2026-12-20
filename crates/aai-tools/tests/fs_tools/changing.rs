//! `fs.write`, `fs.edit`, `fs.delete` and `fs.move`.

use super::*;

#[tokio::test]
async fn write_creates_and_overwrites_files() {
    let f = Fixture::new().await;
    let r = call(
        &f,
        "fs.write",
        json!({"path": "docs/guide/intro.md", "content": "# Intro\n"}),
    )
    .await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(f.read("docs/guide/intro.md"), "# Intro\n");
    assert_eq!(r.files_modified, vec!["docs/guide/intro.md"]);
    assert_eq!(r.data["created"], true);
    assert!(!r.untrusted);

    let r = call(
        &f,
        "fs.write",
        json!({"path": "docs/guide/intro.md", "content": "replaced"}),
    )
    .await;
    assert_eq!(r.data["created"], false);
    assert_eq!(f.read("docs/guide/intro.md"), "replaced");

    let r = call(
        &f,
        "fs.write",
        json!({"path": "docs/guide/intro.md", "content": "again", "overwrite": false}),
    )
    .await;
    assert!(error_of(&r).1.contains("already exists"));
    assert_eq!(f.read("docs/guide/intro.md"), "replaced");

    let r = call(&f, "fs.write", json!({"path": "docs", "content": "x"})).await;
    assert!(error_of(&r).1.contains("is a directory"));

    // Backslash separators address the same file, and no temp files are left behind.
    let r = call(
        &f,
        "fs.write",
        json!({"path": "docs\\guide\\intro.md", "content": "via backslash"}),
    )
    .await;
    assert_eq!(r.files_modified, vec!["docs/guide/intro.md"]);
    let names: Vec<String> = std::fs::read_dir(f.path("docs/guide"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["intro.md"]);
}

#[tokio::test]
async fn edit_replaces_exactly_one_match_or_fails_without_changing_anything() {
    let f = Fixture::new().await;
    let original = "let a = 1;\nlet b = 2;\nlet a = 1;\n";
    f.write("code.rs", original);

    // Unique match.
    let r = call(
        &f,
        "fs.edit",
        json!({"path": "code.rs", "old_string": "let b = 2;", "new_string": "let b = 20;"}),
    )
    .await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(f.read("code.rs"), "let a = 1;\nlet b = 20;\nlet a = 1;\n");
    assert_eq!(r.files_modified, vec!["code.rs"]);
    assert_eq!(r.data["replacements"], 1);

    // Missing match.
    let before = f.read("code.rs");
    let r = call(
        &f,
        "fs.edit",
        json!({"path": "code.rs", "old_string": "let c = 3;", "new_string": "x"}),
    )
    .await;
    assert_eq!(r.status, ToolStatus::Error);
    assert!(error_of(&r).1.contains("was not found"));
    assert_eq!(f.read("code.rs"), before);
    assert!(r.files_modified.is_empty());

    // Ambiguous match.
    let r = call(
        &f,
        "fs.edit",
        json!({"path": "code.rs", "old_string": "let a = 1;", "new_string": "let a = 9;"}),
    )
    .await;
    assert_eq!(r.status, ToolStatus::Error);
    assert!(error_of(&r).1.contains("matches 2 places"));
    assert_eq!(f.read("code.rs"), before);

    // Explicit replace_all.
    let r = call(&f, "fs.edit", json!({"path": "code.rs", "old_string": "let a = 1;", "new_string": "let a = 9;", "replace_all": true})).await;
    assert_eq!(r.data["replacements"], 2);
    assert_eq!(f.read("code.rs"), "let a = 9;\nlet b = 20;\nlet a = 9;\n");

    // No-op and missing-file edits are errors.
    let r = call(
        &f,
        "fs.edit",
        json!({"path": "code.rs", "old_string": "same", "new_string": "same"}),
    )
    .await;
    assert_eq!(error_of(&r).0, "invalid_arguments");
    let r = call(
        &f,
        "fs.edit",
        json!({"path": "missing.rs", "old_string": "a", "new_string": "b"}),
    )
    .await;
    assert_eq!(error_of(&r).0, "io");

    // Non-UTF-8 files are left untouched rather than corrupted.
    std::fs::write(f.path("latin1.txt"), [b'c', b'a', b'f', 0xe9]).unwrap();
    let r = call(
        &f,
        "fs.edit",
        json!({"path": "latin1.txt", "old_string": "caf", "new_string": "tea"}),
    )
    .await;
    assert!(error_of(&r).1.contains("not valid UTF-8"));
    assert_eq!(
        std::fs::read(f.path("latin1.txt")).unwrap(),
        [b'c', b'a', b'f', 0xe9]
    );
}

#[tokio::test]
async fn delete_removes_files_and_requires_recursive_for_full_directories() {
    let f = Fixture::new().await;
    f.write("gone.txt", "x");
    f.write("tree/a/b.txt", "x");
    std::fs::create_dir(f.path("empty")).unwrap();

    let r = call(&f, "fs.delete", json!({"path": "gone.txt"})).await;
    assert!(r.is_success(), "{r:?}");
    assert!(!f.path("gone.txt").exists());
    assert_eq!(r.files_modified, vec!["gone.txt"]);

    let r = call(&f, "fs.delete", json!({"path": "empty"})).await;
    assert!(r.is_success());

    let r = call(&f, "fs.delete", json!({"path": "tree"})).await;
    assert_eq!(r.status, ToolStatus::Error);
    assert!(error_of(&r).1.contains("recursive=true"));
    assert!(f.path("tree/a/b.txt").exists());

    let r = call_approved(&f, "fs.delete", json!({"path": "tree", "recursive": true})).await;
    assert!(r.is_success());
    assert!(!f.path("tree").exists());

    let r = call(&f, "fs.delete", json!({"path": "gone.txt"})).await;
    assert_eq!(error_of(&r).0, "io");

    // The workspace root itself is off limits.
    for root in [".", "./"] {
        let r = call(&f, "fs.delete", json!({"path": root, "recursive": true})).await;
        assert_eq!(error_of(&r).0, "policy_denied");
    }
    assert!(f.dir.path().exists());
}

#[tokio::test]
async fn deleting_a_link_inside_the_workspace_never_touches_what_is_outside() {
    let f = Fixture::new().await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("precious.txt"), "keep").unwrap();
    make_dir_link(&f.path("link"), outside.path());

    let r = call(&f, "fs.delete", json!({"path": "link", "recursive": true})).await;
    assert_eq!(error_of(&r).0, "path_rejected");
    assert!(outside.path().join("precious.txt").exists());

    // Deleting the directory that contains the link removes the link, not its target's contents.
    f.write("holder/file.txt", "x");
    make_dir_link(&f.path("holder").join("inner-link"), outside.path());
    let r = call_approved(
        &f,
        "fs.delete",
        json!({"path": "holder", "recursive": true}),
    )
    .await;
    assert!(r.is_success(), "{r:?}");
    assert!(!f.path("holder").exists());
    assert_eq!(
        std::fs::read_to_string(outside.path().join("precious.txt")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn move_renames_within_the_workspace() {
    let f = Fixture::new().await;
    f.write("old/name.txt", "payload");
    f.write("taken.txt", "occupied");

    let r = call(
        &f,
        "fs.move",
        json!({"from": "old/name.txt", "to": "new/place/renamed.txt"}),
    )
    .await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(f.read("new/place/renamed.txt"), "payload");
    assert!(!f.path("old/name.txt").exists());
    assert_eq!(
        r.files_modified,
        vec!["old/name.txt", "new/place/renamed.txt"]
    );

    let r = call(
        &f,
        "fs.move",
        json!({"from": "new/place/renamed.txt", "to": "taken.txt"}),
    )
    .await;
    assert!(error_of(&r).1.contains("already exists"));
    assert_eq!(f.read("taken.txt"), "occupied");

    let r = call(
        &f,
        "fs.move",
        json!({"from": "new/place/renamed.txt", "to": "taken.txt", "overwrite": true}),
    )
    .await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(f.read("taken.txt"), "payload");

    // Directories move too, but not into themselves, and the root never moves.
    let r = call(&f, "fs.move", json!({"from": "new", "to": "archive/new"})).await;
    assert!(r.is_success(), "{r:?}");
    assert!(f.path("archive/new/place").is_dir());
    let r = call(
        &f,
        "fs.move",
        json!({"from": "archive", "to": "archive/sub/again"}),
    )
    .await;
    assert_eq!(error_of(&r).0, "invalid_arguments");
    let r = call(&f, "fs.move", json!({"from": ".", "to": "elsewhere"})).await;
    assert_eq!(error_of(&r).0, "policy_denied");
    let r = call(&f, "fs.move", json!({"from": "ghost.txt", "to": "x.txt"})).await;
    assert_eq!(error_of(&r).0, "io");
}
