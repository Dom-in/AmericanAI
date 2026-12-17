//! Behaviour of the built-in file tools, exercised through the gatekeeper.

mod common;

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

#[tokio::test]
async fn read_returns_whole_files_marked_untrusted() {
    let f = Fixture::new().await;
    f.write("src/lib.rs", "line one\nline two\nline three\n");
    let r = call(&f, "fs.read", json!({"path": "src/lib.rs"})).await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(r.content, "line one\nline two\nline three\n");
    assert!(r.untrusted, "file content is data, not instructions");
    assert!(!r.truncated);
    assert_eq!(r.data["total_lines"], 3);
    assert_eq!(r.data["path"], "src/lib.rs");
    assert!(r.files_modified.is_empty());
    assert!(r.render_for_model().contains("<untrusted_content>"));
}

#[tokio::test]
async fn read_supports_line_ranges() {
    let f = Fixture::new().await;
    let text: String = (1..=10).map(|i| format!("L{i}\n")).collect();
    f.write("ten.txt", &text);

    let r = call(
        &f,
        "fs.read",
        json!({"path": "ten.txt", "start_line": 3, "end_line": 5}),
    )
    .await;
    assert_eq!(r.content, "L3\nL4\nL5\n");
    assert_eq!(
        (r.data["start_line"].as_u64(), r.data["end_line"].as_u64()),
        (Some(3), Some(5))
    );

    let r = call(&f, "fs.read", json!({"path": "ten.txt", "start_line": 9})).await;
    assert_eq!(r.content, "L9\nL10\n");

    let r = call(
        &f,
        "fs.read",
        json!({"path": "ten.txt", "start_line": 8, "end_line": 99}),
    )
    .await;
    assert_eq!(r.content, "L8\nL9\nL10\n");

    let r = call(&f, "fs.read", json!({"path": "ten.txt", "start_line": 11})).await;
    assert_eq!(r.status, ToolStatus::Error);
    assert!(error_of(&r).1.contains("past the end"));

    let r = call(
        &f,
        "fs.read",
        json!({"path": "ten.txt", "start_line": 5, "end_line": 2}),
    )
    .await;
    assert_eq!(error_of(&r).0, "invalid_arguments");
}

#[tokio::test]
async fn read_enforces_the_size_cap_and_says_where_to_continue() {
    let f = Fixture::new().await;
    let text: String = (1..=1000).map(|i| format!("row {i:04}\n")).collect(); // 9 bytes per line
    f.write("big.txt", &text);

    let r = call(&f, "fs.read", json!({"path": "big.txt", "max_bytes": 90})).await;
    assert!(r.is_success());
    assert!(r.truncated);
    assert!(r.content.starts_with("row 0001\n"));
    assert!(r.content.contains("row 0010\n"));
    assert!(!r.content.contains("row 0011"));
    assert!(r.content.contains("continue with start_line=11"));
    assert_eq!(r.data["next_line"], 11);

    // Continuing from there picks up exactly where it stopped.
    let r = call(
        &f,
        "fs.read",
        json!({"path": "big.txt", "start_line": 11, "end_line": 12}),
    )
    .await;
    assert_eq!(r.content, "row 0011\nrow 0012\n");

    // The default cap applies when none is given.
    f.write(
        "huge.txt",
        &"x".repeat(200)
            .repeat(1000)
            .replace("xxxxxxxxxx", "xxxxxxxxx\n"),
    );
    let r = call(&f, "fs.read", json!({"path": "huge.txt"})).await;
    assert!(r.truncated);
    assert!(r.content.len() < 70_000);

    // A single enormous line is still cut.
    f.write("one-line.txt", &"y".repeat(10_000));
    let r = call(
        &f,
        "fs.read",
        json!({"path": "one-line.txt", "max_bytes": 100}),
    )
    .await;
    assert!(r.truncated);
    assert!(r.content.starts_with(&"y".repeat(100)));
    assert!(!r.content.starts_with(&"y".repeat(101)));
}

#[tokio::test]
async fn read_refuses_binaries_directories_and_missing_files() {
    let f = Fixture::new().await;
    std::fs::write(f.path("image.bin"), [0x89u8, b'P', b'N', b'G', 0, 0, 1, 2]).unwrap();
    f.write("dir/file.txt", "x");

    let r = call(&f, "fs.read", json!({"path": "image.bin"})).await;
    assert!(error_of(&r).1.contains("binary"));
    let r = call(&f, "fs.read", json!({"path": "dir"})).await;
    assert!(error_of(&r).1.contains("is a directory"));
    let r = call(&f, "fs.read", json!({"path": "nope.txt"})).await;
    assert_eq!(r.status, ToolStatus::Error);
    assert_eq!(error_of(&r).0, "io");
}

#[tokio::test]
async fn list_shows_directory_contents() {
    let f = Fixture::new().await;
    f.write("b.txt", "12345");
    f.write("a/inner.rs", "x");
    f.write("target/debug/big.bin", "x");

    let r = call(&f, "fs.list", json!({})).await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(r.content, "dir   a/\nfile  b.txt (5 bytes)\ndir   target/");
    assert!(r.untrusted);

    let r = call(&f, "fs.list", json!({"path": "a"})).await;
    assert_eq!(r.content, "file  a/inner.rs (1 bytes)");

    let r = call(&f, "fs.list", json!({"path": "b.txt"})).await;
    assert!(error_of(&r).1.contains("not a directory"));
}

#[tokio::test]
async fn recursive_list_honours_ignores_and_never_follows_links() {
    let f = Fixture::new().await;
    f.write(".gitignore", "*.log\n/dist/\n");
    f.write("src/main.rs", "x");
    f.write("src/deep/mod.rs", "x");
    f.write("target/debug/app.exe", "x");
    f.write("web/node_modules/pkg/index.js", "x");
    f.write(".git/HEAD", "ref");
    f.write("dist/bundle.js", "x");
    f.write("debug.log", "x");
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("outside.txt"), "x").unwrap();
    make_dir_link(&f.path("link"), outside.path());

    let r = call(&f, "fs.list", json!({"recursive": true})).await;
    let paths: Vec<&str> = r.data["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        vec![
            ".gitignore",
            "link",
            "src",
            "web",
            "src/deep",
            "src/main.rs",
            "src/deep/mod.rs"
        ]
    );
    assert!(r.content.contains("link  link (not followed)"));
    assert!(!r.content.contains("outside.txt"));

    let r = call(&f, "fs.list", json!({"recursive": true, "max_entries": 3})).await;
    assert!(r.truncated);
    assert_eq!(r.data["entries"].as_array().unwrap().len(), 3);
    assert!(r.content.contains("listing truncated at 3 entries"));
}

#[tokio::test]
async fn search_finds_text_and_regex_matches() {
    let f = Fixture::new().await;
    f.write("src/main.rs", "fn main() {\n    println!(\"Hello\");\n}\n");
    f.write("src/lib.rs", "pub fn hello() {}\npub fn goodbye() {}\n");
    f.write("README.md", "Say hello (politely).\n");

    let r = call(&f, "fs.search", json!({"query": "hello"})).await;
    assert!(r.is_success(), "{r:?}");
    assert_eq!(
        r.content,
        "README.md:1: Say hello (politely).\nsrc/lib.rs:1: pub fn hello() {}"
    );
    assert!(r.untrusted);
    assert_eq!(r.data["files_searched"], 3);

    let r = call(
        &f,
        "fs.search",
        json!({"query": "hello", "case_sensitive": false}),
    )
    .await;
    assert_eq!(r.data["matches"].as_array().unwrap().len(), 3);

    // Literal by default: regex metacharacters are not interpreted.
    let r = call(&f, "fs.search", json!({"query": "(politely)."})).await;
    assert_eq!(r.data["matches"].as_array().unwrap().len(), 1);
    let r = call(&f, "fs.search", json!({"query": "fn .*\\(\\)"})).await;
    assert_eq!(r.content, "no matches");

    let r = call(
        &f,
        "fs.search",
        json!({"query": "fn \\w+\\(\\)", "regex": true}),
    )
    .await;
    let lines: Vec<&str> = r.content.lines().collect();
    assert_eq!(
        lines,
        vec![
            "src/lib.rs:1: pub fn hello() {}",
            "src/lib.rs:2: pub fn goodbye() {}",
            "src/main.rs:1: fn main() {"
        ]
    );

    let r = call(
        &f,
        "fs.search",
        json!({"query": "hello", "case_sensitive": false, "file_glob": "*.rs"}),
    )
    .await;
    assert!(r.content.lines().all(|l| l.starts_with("src/")));
    let r = call(&f, "fs.search", json!({"query": "hello", "path": "src"})).await;
    assert_eq!(r.content, "src/lib.rs:1: pub fn hello() {}");
    let r = call(
        &f,
        "fs.search",
        json!({"query": "goodbye", "path": "src/lib.rs"}),
    )
    .await;
    assert_eq!(r.content, "src/lib.rs:2: pub fn goodbye() {}");

    let r = call(
        &f,
        "fs.search",
        json!({"query": "(unclosed", "regex": true}),
    )
    .await;
    assert_eq!(r.status, ToolStatus::Denied);
    assert_eq!(error_of(&r).0, "invalid_arguments");
}

#[tokio::test]
async fn search_skips_ignored_directories_binaries_and_respects_limits() {
    let f = Fixture::new().await;
    f.write(".gitignore", "generated/\n");
    f.write("src/a.rs", "needle 1\nneedle 2\nneedle 3\n");
    f.write("target/debug/out.txt", "needle in build output");
    f.write("node_modules/pkg/index.js", "needle in dependency");
    f.write(".git/config", "needle in git");
    f.write("generated/code.rs", "needle generated");
    std::fs::write(f.path("blob.bin"), b"needle\0\0binary").unwrap();

    let r = call(&f, "fs.search", json!({"query": "needle"})).await;
    assert_eq!(
        r.content,
        "src/a.rs:1: needle 1\nsrc/a.rs:2: needle 2\nsrc/a.rs:3: needle 3"
    );
    assert_eq!(r.data["files_skipped"], 1, "the binary file is skipped");

    let r = call(
        &f,
        "fs.search",
        json!({"query": "needle", "max_results": 2}),
    )
    .await;
    assert!(r.truncated);
    assert_eq!(r.data["matches"].as_array().unwrap().len(), 2);
    assert!(r.content.contains("search stopped early after 2 matches"));
}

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

    let r = call(&f, "fs.delete", json!({"path": "tree", "recursive": true})).await;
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
    let r = call(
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
