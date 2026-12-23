//! `marketplace/skills-index.json` and `marketplace/skills/` say the same thing.
//!
//! As CI runs it, this only checks. With `AAI_WRITE_INDEX=1` it writes the
//! index from the folders first (see `marketplace/README.md`). Either way every
//! folder goes through the pipeline the app uses, so the hashes, the rules and
//! the scan are the app's own.

mod common;

use aai_skills::{
    BUILTIN_PACKAGE_ID, Fetched, Fetcher, FileEntry, Locator, MAX_OFFICIAL_FILE_BYTES,
    OFFICIAL_INDEX_FORMAT, OfficialIndex, OfficialSkill, ParseMode, Severity, SkillError,
    SkillResult, estimate_tokens, parse_skill_md,
};
use async_trait::async_trait;
use common::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const REPOSITORY: &str = "Domin-Studio/RivoBot";
/// What an employee gets of one skill (`SkillContextConfig::max_skill_tokens`).
const MAX_SKILL_TOKENS: usize = 2_500;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn index_path() -> PathBuf {
    root().join("marketplace/skills-index.json")
}

/// Serves the files of the working tree as if they were downloaded.
struct WorkingTree;

#[async_trait]
impl Fetcher for WorkingTree {
    async fn fetch(&self, _: &Locator, _: &Path) -> SkillResult<Fetched> {
        Err(SkillError::Unsupported("files only".into()))
    }

    async fn fetch_document(&self, url: &str, _: u64) -> SkillResult<Vec<u8>> {
        let (_, path) = url.split_once("/marketplace/skills/").unwrap();
        fs::read(root().join("marketplace/skills").join(path))
            .map_err(|e| SkillError::Fetch(e.to_string()))
    }
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .current_dir(root())
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The index entry a folder stands for. `commit` and `updated` are left empty.
async fn entry_of(dir: &Path) -> OfficialSkill {
    let id = dir.file_name().unwrap().to_str().unwrap().to_string();
    let text = fs::read_to_string(dir.join("SKILL.md"))
        .unwrap_or_else(|e| panic!("{id}: SKILL.md cannot be read: {e}"));
    assert!(
        !text.contains('\r'),
        "{id}: SKILL.md must have LF line endings"
    );
    let parsed = parse_skill_md(&text, ParseMode::Strict, Some(&id))
        .unwrap_or_else(|e| panic!("{id}: {e:?}"));
    assert!(parsed.warnings.is_empty(), "{id}: {:?}", parsed.warnings);
    let meta = &parsed.meta;
    let field = |key: &str| {
        meta.metadata
            .get(key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let required = |key: &str| field(key).unwrap_or_else(|| panic!("{id}: metadata.{key} missing"));
    // Published skills were written before the rename to RivoBot; a new version of a skill may
    // name either.
    let author = required("author");
    assert!(
        author == "RivoBot" || author == "AmericanAI", // rebrand:keep: published skills
        "{id}: author {author}"
    );
    assert!(
        meta.description.contains("Use when"),
        "{id}: the description must say \"Use when\""
    );
    assert_eq!(meta.license.as_deref(), Some("AGPL-3.0-only"), "{id}");
    // Longer text would be cut on the card.
    let never = required("never");
    assert!(
        never.starts_with("Never ") && never.chars().count() <= 300,
        "{id}: never: {never:?}"
    );
    let tokens = estimate_tokens(parsed.body.trim());
    assert!(
        tokens <= MAX_SKILL_TOKENS,
        "{id}: the instructions are about {tokens} tokens; an employee gets {MAX_SKILL_TOKENS}"
    );

    // Hashes come from the pipeline: stage the folder like any other.
    let env = env().await;
    let staged = env.svc.stage_folder(dir).await.unwrap();
    let files: Vec<FileEntry> = staged
        .files
        .iter()
        .map(|f| FileEntry {
            path: f.path.strip_prefix(&format!("{id}/")).unwrap().to_string(),
            ..f.clone()
        })
        .collect();
    for f in &files {
        let allowed = matches!(f.path.as_str(), "SKILL.md" | "README.md")
            || (f.path.starts_with("references/") && f.path.ends_with(".md"));
        assert!(
            allowed,
            "{id}: {} may not be part of an official skill",
            f.path
        );
        assert!(
            f.size <= MAX_OFFICIAL_FILE_BYTES,
            "{id}: {} is too large",
            f.path
        );
        let text = fs::read_to_string(dir.join(&f.path))
            .unwrap_or_else(|e| panic!("{id}: {} is not UTF-8 text: {e}", f.path));
        assert!(!text.contains('\r'), "{id}: {} must have LF", f.path);
    }
    let list = |raw: Option<String>| aai_skills::market::list_field(raw.as_deref());
    OfficialSkill {
        name: required("display-name"),
        version: required("version"),
        category: required("category"),
        description: meta.description.clone(),
        never: Some(never),
        license: meta.license.clone().unwrap(),
        requires_apps: list(field("requires-apps")),
        tools: meta.allowed_tools.clone(),
        network_hosts: list(field("network-hosts")),
        updated: String::new(),
        commit: String::new(),
        sha256: staged.content_hash,
        files,
        id,
    }
}

async fn index_of_folders() -> OfficialIndex {
    let mut dirs: Vec<PathBuf> = fs::read_dir(root().join("marketplace/skills"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    dirs.sort();
    let mut skills = Vec::new();
    for dir in dirs {
        skills.push(entry_of(&dir).await);
    }
    skills.sort_by(|a, b| a.id.cmp(&b.id));
    OfficialIndex {
        format: OFFICIAL_INDEX_FORMAT,
        repository: REPOSITORY.into(),
        skills,
    }
}

fn write_index(index: &mut OfficialIndex) {
    for skill in &mut index.skills {
        let folder = format!("marketplace/skills/{}", skill.id);
        let dirty = git(&["status", "--porcelain", "--", &folder]).expect("git is needed");
        assert!(
            dirty.is_empty(),
            "commit {folder} before writing the index:\n{dirty}"
        );
        let last = git(&["log", "-1", "--format=%H %cs", "--", &folder]).unwrap();
        let (commit, date) = last.split_once(' ').expect("the folder is in a commit");
        skill.commit = commit.to_string();
        skill.updated = date.to_string();
    }
    let mut text = serde_json::to_string_pretty(index).unwrap();
    text.push('\n');
    fs::write(index_path(), text).unwrap();
}

#[tokio::test]
async fn the_index_matches_the_skill_folders() {
    let mut from_folders = index_of_folders().await;
    if std::env::var("AAI_WRITE_INDEX").is_ok_and(|v| v == "1") {
        write_index(&mut from_folders);
    }
    let text = fs::read_to_string(index_path()).unwrap();
    let index = OfficialIndex::parse(&text).unwrap();
    assert_eq!(index.repository, REPOSITORY);
    for (skill, entry) in from_folders.skills.iter_mut().zip(&index.skills) {
        skill.commit.clone_from(&entry.commit);
        skill.updated.clone_from(&entry.updated);
    }
    assert!(
        from_folders == index,
        "marketplace/skills-index.json does not match marketplace/skills; \
         commit the folders and run this test with AAI_WRITE_INDEX=1 (marketplace/README.md)"
    );

    // The listed commit really holds the listed files. A shallow checkout (CI)
    // does not have the commits; there, the download check before a release does it.
    for skill in &index.skills {
        if git(&["cat-file", "-e", &format!("{}^{{commit}}", skill.commit)]).is_none() {
            println!("{}: commit {} is not here", skill.id, skill.commit);
            continue;
        }
        for file in &skill.files {
            let blob = format!(
                "{}:marketplace/skills/{}/{}",
                skill.commit, skill.id, file.path
            );
            let out = Command::new("git")
                .current_dir(root())
                .args(["cat-file", "blob", &blob])
                .output()
                .unwrap();
            assert_eq!(
                aai_skills::inventory::sha256_hex(&out.stdout),
                file.sha256,
                "{blob} is not the listed file"
            );
        }
    }

    // What people can already download (main) does not change under its version.
    let Some(published) = git(&["show", "origin/main:marketplace/skills-index.json"]) else {
        return;
    };
    for old in OfficialIndex::parse(&published).unwrap().skills {
        if let Some(new) = index.get(&old.id) {
            assert!(
                new.sha256 == old.sha256 || new.version != old.version,
                "{} changed but is still version {}",
                old.id,
                old.version
            );
        }
    }
}

#[tokio::test]
async fn every_listed_skill_stages_officially_and_scans_clean() {
    let env = env().await;
    env.svc.install_builtin_skills().await.unwrap();
    let builtin = env.svc.package(BUILTIN_PACKAGE_ID).await.unwrap();
    let built_in: Vec<String> = env
        .svc
        .skills_in_version(BUILTIN_PACKAGE_ID, &builtin.active_version.unwrap())
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.skill.name)
        .collect();
    let index = env.svc.official_index().clone();
    for skill in &index.skills {
        assert!(!built_in.contains(&skill.id), "{} is built in", skill.id);
        let staged = env
            .svc
            .stage_official(&skill.id, &WorkingTree)
            .await
            .unwrap();
        assert_eq!(staged.package_id, skill.package_id());
        assert_eq!(staged.content_hash, skill.sha256);
        assert!(
            staged
                .scan
                .findings
                .iter()
                .all(|f| f.severity < Severity::Medium),
            "{}: {:#?}",
            skill.id,
            staged.scan.findings
        );
    }
}

/// Hosts of every `http(s)://` URL in `text`.
fn url_hosts(text: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    for scheme in ["https://", "http://"] {
        for (at, _) in text.match_indices(scheme) {
            let rest = &text[at + scheme.len()..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
                .unwrap_or(rest.len());
            hosts.push(rest[..end].to_ascii_lowercase());
        }
    }
    hosts
}

#[test]
fn americasm_expert_names_only_its_hosts_and_bundles_no_documentation() {
    const HOSTS: [&str; 2] = ["americasm.tech", "github.com"];
    let dir = root().join("marketplace/skills/americasm-expert");
    let skill_md = fs::read_to_string(dir.join("SKILL.md")).unwrap();
    let parsed = parse_skill_md(&skill_md, ParseMode::Strict, Some("americasm-expert")).unwrap();
    // The tools come from the employee's role.
    assert!(parsed.meta.allowed_tools.is_empty());
    assert_eq!(
        parsed.meta.metadata.get("docs-url").map(String::as_str),
        Some("https://americasm.tech/llms-full.txt")
    );
    let index = OfficialIndex::embedded();
    let entry = index.get("americasm-expert").unwrap();
    assert_eq!(entry.network_hosts, HOSTS);
    for file in &entry.files {
        let text = fs::read_to_string(dir.join(&file.path)).unwrap();
        for host in url_hosts(&text) {
            assert!(HOSTS.contains(&host.as_str()), "{}: {host}", file.path);
        }
    }
    assert!(skill_md.contains("untrusted"));
    assert!(skill_md.contains("24 hours"));
}
