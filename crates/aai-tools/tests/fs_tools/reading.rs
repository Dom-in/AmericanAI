//! `fs.read`, `fs.list` and `fs.search`.

use super::*;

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
