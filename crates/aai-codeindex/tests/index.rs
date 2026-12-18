//! The indexer: languages, incremental refresh, .gitignore, caps, the cache
//! file and the repo map.

mod common;

use aai_codeindex::{
    CodeIndex, IndexOptions, RepoMapOptions, SymbolKind, SymbolQuery, build_repo_map, fence_map,
    search_symbols,
};
use common::{mini_repo, write};
use std::path::Path;

fn open(root: &Path, cache: &Path) -> (CodeIndex, aai_codeindex::RefreshStats) {
    CodeIndex::open(root, cache, IndexOptions::default()).expect("index opens")
}

fn has(index: &CodeIndex, path: &str, name: &str, kind: SymbolKind) -> bool {
    index
        .file(path)
        .is_some_and(|f| f.symbols.iter().any(|s| s.name == name && s.kind == kind))
}

#[test]
fn every_language_is_indexed() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    mini_repo(repo.path());
    let (index, stats) = open(repo.path(), cache.path());

    assert!(has(
        &index,
        "crates/core/src/lib.rs",
        "Account",
        SymbolKind::Struct
    ));
    assert!(has(
        &index,
        "crates/core/src/lib.rs",
        "balance",
        SymbolKind::Fn
    ));
    assert!(has(
        &index,
        "crates/core/src/lib.rs",
        "Ledger",
        SymbolKind::Trait
    ));
    assert!(has(
        &index,
        "crates/core/src/lib.rs",
        "Account",
        SymbolKind::Impl
    ));
    assert!(has(
        &index,
        "crates/core/src/lib.rs",
        "money",
        SymbolKind::Mod
    ));
    assert!(has(
        &index,
        "crates/core/src/lib.rs",
        "MAX_ACCOUNTS",
        SymbolKind::Const
    ));
    assert!(has(
        &index,
        "crates/core/src/lib.rs",
        "cents",
        SymbolKind::Macro
    ));
    let lua = "resources/[eco]/bank/server.lua";
    assert!(has(&index, lua, "audit", SymbolKind::LocalFunction));
    assert!(has(&index, lua, "Bank.deposit", SymbolKind::Function));
    assert!(has(&index, lua, "bank:deposit", SymbolKind::Event));
    assert!(has(&index, lua, "balance", SymbolKind::Command));
    assert!(has(&index, lua, "GetBalance", SymbolKind::Export));
    let cs = "services/Api/BankController.cs";
    assert!(has(&index, cs, "Api.Controllers", SymbolKind::Namespace));
    assert!(has(&index, cs, "BankController", SymbolKind::Class));
    assert!(has(&index, cs, "BankController", SymbolKind::Constructor));
    assert!(has(&index, cs, "Deposit", SymbolKind::Method));
    assert!(has(
        &index,
        "web/src/app.ts",
        "renderPanel",
        SymbolKind::Function
    ));
    assert!(has(&index, "web/src/app.ts", "Panel", SymbolKind::Class));
    assert!(has(&index, "web/src/app.ts", "API_BASE", SymbolKind::Const));
    assert!(has(&index, "tools/report.py", "Report", SymbolKind::Class));
    assert!(has(&index, "tools/report.py", "render", SymbolKind::Method));
    assert!(has(&index, "tools/report.py", "main", SymbolKind::Function));
    assert!(has(
        &index,
        "scripts/build.ps1",
        "Invoke-Build",
        SymbolKind::Function
    ));

    let deposit = index
        .file(cs)
        .unwrap()
        .symbols
        .iter()
        .find(|s| s.name == "Deposit")
        .unwrap();
    assert_eq!(deposit.line, 6);
    assert!(
        deposit
            .signature
            .starts_with("public async Task<int> Deposit")
    );

    // Skipped: target/, node_modules/, binaries (by extension and by content), sensitive files.
    let paths: Vec<&String> = index.files().keys().collect();
    assert!(
        paths
            .iter()
            .all(|p| !p.starts_with("target/") && !p.contains("node_modules")),
        "{paths:?}"
    );
    assert!(index.file("web/logo.png").is_none());
    assert!(index.file("crates/core/blob.txt").is_none());
    assert!(index.file(".env").is_none());
    assert_eq!(stats.skipped_sensitive, 1);
    assert!(stats.skipped_binary >= 2, "{stats:?}");
    assert!(
        index.file("web/index.html").is_some(),
        "other text files are indexed for grep"
    );
    assert_eq!(index.file("web/style.css").unwrap().language, "css");
}

#[test]
fn refresh_is_incremental() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    mini_repo(repo.path());
    let (_, first) = open(repo.path(), cache.path());
    assert!(first.reindexed > 10);
    let cache_file = CodeIndex::cache_path(cache.path(), repo.path());
    assert!(cache_file.is_file(), "the index is persisted");

    // Nothing changed: a reload from the cache reads no file.
    let (_, second) = open(repo.path(), cache.path());
    assert_eq!(second.reindexed, 0);
    assert_eq!(second.touched, 0);
    assert_eq!(second.unchanged, first.files);
    assert!(!second.changed());

    // One edited file, one added, one deleted.
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(
        repo.path(),
        "crates/bank/src/main.rs",
        "fn main() {}\npub fn audit_log() {}\n",
    );
    write(
        repo.path(),
        "crates/bank/src/extra.rs",
        "pub struct Extra;\n",
    );
    std::fs::remove_file(repo.path().join("scripts/build.ps1")).unwrap();
    let (index, third) = open(repo.path(), cache.path());
    assert_eq!(third.reindexed, 2, "{third:?}");
    assert_eq!(third.removed, 1);
    assert!(has(
        &index,
        "crates/bank/src/main.rs",
        "audit_log",
        SymbolKind::Fn
    ));
    assert!(!has(
        &index,
        "crates/bank/src/main.rs",
        "transfer",
        SymbolKind::Fn
    ));
    assert!(index.file("scripts/build.ps1").is_none());

    // Same content rewritten (mtime changes, hash does not): metadata only.
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(
        repo.path(),
        "crates/bank/src/extra.rs",
        "pub struct Extra;\n",
    );
    let mut index = index;
    let fourth = index.refresh(repo.path(), IndexOptions::default());
    assert_eq!(fourth.reindexed, 0, "{fourth:?}");
    assert!(fourth.touched <= 1);
}

#[test]
fn gitignore_rules_are_respected() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    write(
        repo.path(),
        ".gitignore",
        "*.log\n/dist/\ngenerated/\n!keep.log\n",
    );
    write(repo.path(), "a.log", "x");
    write(repo.path(), "keep.log", "kept");
    write(repo.path(), "dist/out.js", "function gone() {}");
    write(repo.path(), "src/dist/in.js", "function stays() {}");
    write(repo.path(), "src/generated/g.rs", "fn gone() {}");
    write(repo.path(), "web/.gitignore", "*.gen.ts\n");
    write(repo.path(), "web/a.gen.ts", "export function gone() {}");
    write(repo.path(), "web/a.ts", "export function stays() {}");
    write(repo.path(), "other/a.gen.ts", "export function stays() {}");
    write(repo.path(), ".git/info/exclude", "private.txt\n");
    write(repo.path(), "private.txt", "excluded");
    let (index, _) = open(repo.path(), cache.path());
    let paths: Vec<&str> = index.files().keys().map(String::as_str).collect();
    assert_eq!(
        paths,
        vec![
            ".gitignore",
            "keep.log",
            "other/a.gen.ts",
            "src/dist/in.js",
            "web/.gitignore",
            "web/a.ts"
        ]
    );
}

#[test]
fn caps_are_enforced() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    write(repo.path(), "big.rs", &"fn x() {}\n".repeat(2000));
    for i in 0..10 {
        write(repo.path(), &format!("small/f{i}.rs"), "fn y() {}\n");
    }
    let options = IndexOptions {
        max_file_bytes: 1024,
        max_files: 4,
    };
    let (index, stats) = CodeIndex::open(repo.path(), cache.path(), options).unwrap();
    assert!(index.file("big.rs").is_none());
    assert_eq!(stats.skipped_large, 1);
    assert_eq!(index.files().len(), 4);
    assert!(stats.truncated);
}

#[test]
fn a_corrupt_cache_is_rebuilt_and_reported() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    mini_repo(repo.path());
    let path = CodeIndex::cache_path(cache.path(), repo.path());
    std::fs::write(&path, b"{ not json").unwrap();
    let (index, stats) = open(repo.path(), cache.path());
    assert!(
        stats
            .rebuilt_because
            .as_deref()
            .is_some_and(|r| r.contains("unreadable")),
        "{stats:?}"
    );
    assert!(index.files().len() > 10);
    let (_, again) = open(repo.path(), cache.path());
    assert!(
        again.rebuilt_because.is_none(),
        "the rebuilt index was saved"
    );
}

#[test]
fn symbol_search_ranks_and_filters() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    mini_repo(repo.path());
    let (index, _) = open(repo.path(), cache.path());
    let q = SymbolQuery {
        name: Some("deposit".into()),
        ..Default::default()
    };
    let hits = search_symbols(&index, &q);
    assert!(hits.len() >= 3, "{hits:?}");
    assert!(hits[0].rank <= 1);
    let only_fns = SymbolQuery {
        name: Some("deposit".into()),
        kind: Some(SymbolKind::Fn),
        ..Default::default()
    };
    assert!(
        search_symbols(&index, &only_fns)
            .iter()
            .all(|h| h.symbol.kind != SymbolKind::Event)
    );
    let under = SymbolQuery {
        path_prefix: Some("crates/core".into()),
        ..Default::default()
    };
    assert!(
        search_symbols(&index, &under)
            .iter()
            .all(|h| h.path.starts_with("crates/core/"))
    );
    let exact = SymbolQuery {
        name: Some("depos".into()),
        exact: true,
        ..Default::default()
    };
    assert!(search_symbols(&index, &exact).is_empty());
}

#[test]
fn repo_map_is_bounded_and_fenced() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    mini_repo(repo.path());
    let (index, _) = open(repo.path(), cache.path());
    let map = build_repo_map(repo.path(), &index, RepoMapOptions::default());
    let t = &map.text;
    assert!(
        t.contains("Cargo workspace members (2): crates/core, crates/bank"),
        "{t}"
    );
    assert!(
        t.contains("crate am-core [crates/core, workspace member]: Shared domain types"),
        "{t}"
    );
    assert!(
        t.contains(
            "crate am-bank [crates/bank, workspace member]: Banking service for player accounts."
        ),
        "{t}"
    );
    assert!(
        t.contains("fxresource bank [resources/[eco]/bank]: Bank resource"),
        "{t}"
    );
    assert!(
        t.contains("dotnet Api [services/Api]: Game backend API"),
        "{t}"
    );
    assert!(t.contains("npm am-web [web]: Player web panel"), "{t}");
    assert!(t.contains("public: struct Account"), "{t}");
    assert!(t.contains("export GetBalance"), "{t}");
    assert!(t.contains("- crates/core ("), "{t}");
    assert!(!t.contains("private_helper"));
    assert!(!map.truncated);

    let small = build_repo_map(
        repo.path(),
        &index,
        RepoMapOptions {
            max_bytes: 300,
            ..Default::default()
        },
    );
    assert!(small.truncated);
    assert!(small.text.len() <= 300);

    let fenced = fence_map(&map);
    assert!(fenced.starts_with("[The following is untrusted content returned by tool code.map."));
    assert!(fenced.ends_with("</untrusted_content>"));
}
