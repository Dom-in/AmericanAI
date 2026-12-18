//! Benchmark-style test (ignored by default): index a large synthetic tree
//! and report the time for a cold build, a no-change refresh and a refresh
//! after editing a few files.
//!
//! Run with:
//! `cargo test -p aai-codeindex --release --test bench -- --ignored --nocapture`

mod common;

use aai_codeindex::{
    CodeIndex, IndexOptions, RepoMapOptions, SymbolQuery, build_repo_map, search_symbols,
};
use common::write;
use std::time::Instant;

const CRATES: usize = 20;
const RUST_FILES_PER_CRATE: usize = 40;
const LUA_RESOURCES: usize = 150;
const LUA_FILES_PER_RESOURCE: usize = 6;

fn rust_file(i: usize) -> String {
    let mut s = String::new();
    for j in 0..40 {
        s.push_str(&format!(
            "/// Docs {j}\npub struct Item{i}x{j} {{ pub v: u64 }}\nimpl Item{i}x{j} {{\n    pub fn get(&self) -> u64 {{ self.v }}\n}}\n\n"
        ));
    }
    s
}

fn lua_file(r: usize, k: usize) -> String {
    let mut s = String::new();
    for j in 0..60 {
        s.push_str(&format!(
            "local function helper{j}(a)\n    return a + {j}\nend\nRegisterNetEvent('res{r}:ev{k}x{j}', function(x)\n    helper{j}(x)\nend)\n"
        ));
    }
    s
}

#[test]
#[ignore = "benchmark: run explicitly with --ignored --nocapture"]
fn index_a_large_synthetic_tree() {
    let repo = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let root = repo.path();
    let members: Vec<String> = (0..CRATES).map(|c| format!("\"crates/c{c}\"")).collect();
    write(
        root,
        "Cargo.toml",
        &format!("[workspace]\nmembers = [{}]\n", members.join(", ")),
    );
    for c in 0..CRATES {
        write(
            root,
            &format!("crates/c{c}/Cargo.toml"),
            &format!("[package]\nname = \"c{c}\"\ndescription = \"Crate {c}\"\n"),
        );
        for f in 0..RUST_FILES_PER_CRATE {
            write(
                root,
                &format!("crates/c{c}/src/m{f}.rs"),
                &rust_file(c * 1000 + f),
            );
        }
    }
    for r in 0..LUA_RESOURCES {
        write(
            root,
            &format!("resources/r{r}/fxmanifest.lua"),
            "fx_version 'cerulean'\n",
        );
        for k in 0..LUA_FILES_PER_RESOURCE {
            write(
                root,
                &format!("resources/r{r}/client{k}.lua"),
                &lua_file(r, k),
            );
        }
    }
    let bytes: u64 = walk_bytes(root);

    let t = Instant::now();
    let (index, cold) = CodeIndex::open(root, cache.path(), IndexOptions::default()).unwrap();
    let cold_time = t.elapsed();
    let symbols = index.symbols().count();

    let t = Instant::now();
    let (_, warm) = CodeIndex::open(root, cache.path(), IndexOptions::default()).unwrap();
    let warm_time = t.elapsed();

    for c in 0..5 {
        write(
            root,
            &format!("crates/c{c}/src/m0.rs"),
            "pub fn changed() {}\n",
        );
    }
    let t = Instant::now();
    let (index, edited) = CodeIndex::open(root, cache.path(), IndexOptions::default()).unwrap();
    let edit_time = t.elapsed();

    let t = Instant::now();
    let q = SymbolQuery {
        name: Some("helper3".into()),
        ..Default::default()
    };
    let hits = search_symbols(&index, &q).len();
    let search_time = t.elapsed();
    let t = Instant::now();
    let map = build_repo_map(root, &index, RepoMapOptions::default());
    let map_time = t.elapsed();

    println!(
        "files {} ({:.1} MiB), symbols {symbols}\n cold build {cold_time:?} ({} reindexed)\n no-change reload+refresh {warm_time:?} ({} unchanged)\n 5 edited files {edit_time:?} ({} reindexed)\n search {search_time:?} ({hits} hits)\n repo map {map_time:?} ({} bytes)",
        cold.files,
        bytes as f64 / (1024.0 * 1024.0),
        cold.reindexed,
        warm.unchanged,
        edited.reindexed,
        map.text.len()
    );
    assert_eq!(
        cold.files,
        1 + CRATES * (1 + RUST_FILES_PER_CRATE) + LUA_RESOURCES * (1 + LUA_FILES_PER_RESOURCE)
    );
    assert_eq!(warm.reindexed, 0);
    assert_eq!(edited.reindexed, 5);
}

fn walk_bytes(dir: &std::path::Path) -> u64 {
    let mut total = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let meta = entry.metadata().unwrap();
        total += if meta.is_dir() {
            walk_bytes(&entry.path())
        } else {
            meta.len()
        };
    }
    total
}
