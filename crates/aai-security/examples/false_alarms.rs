//! Counts how often the outgoing secret check and the check for planted
//! orders speak up on ordinary files. Nothing is sent anywhere and no value
//! is printed.
//!
//! `cargo run -p aai-security --example false_alarms -- <folder>...`

use aai_security::injection::orders;
use aai_security::{KnownSecrets, find_outgoing_secrets, redact};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAX_BYTES: u64 = 2 * 1024 * 1024;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if e.file_name() != ".git" {
                walk(&e.path(), out);
            }
        } else if kind.is_file() && e.metadata().is_ok_and(|m| m.len() <= MAX_BYTES) {
            out.push(e.path());
        }
    }
}

fn main() {
    let known = KnownSecrets::default();
    for root in std::env::args().skip(1) {
        let mut files = Vec::new();
        walk(Path::new(&root), &mut files);
        let (mut read, mut bytes, mut held, mut told) = (0, 0, 0, 0);
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        for path in files {
            // Binary files are not text and are counted nowhere.
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            read += 1;
            bytes += text.len();
            let found = find_outgoing_secrets(&text, &known);
            if !found.is_empty() {
                held += 1;
                for f in &found {
                    *kinds.entry(f.kind).or_default() += 1;
                    let line = text[..f.start].matches('\n').count() + 1;
                    println!(
                        "secret  {}:{line}  {}  {} characters",
                        path.display(),
                        f.kind,
                        f.end - f.start
                    );
                }
            }
            if let Some(w) = orders(&text).first() {
                told += 1;
                println!(
                    "orders  {}  {}: {}",
                    path.display(),
                    w.rule,
                    redact(&w.excerpt)
                );
            }
        }
        println!(
            "TOTAL {root}: {read} files, {bytes} bytes, {held} files held {kinds:?}, {told} files with orders"
        );
    }
}
