//! Downloading official skills: only what the index lists gets in, it waits
//! for review like everything else, and nobody can pose as official.

mod common;

use aai_skills::inventory::{content_hash, sha256_hex};
use aai_skills::{
    BUILTIN_PACKAGE_ID, Fetched, Fetcher, FileEntry, LocalFetcher, Locator, MarketOrigin,
    MarketState, OfficialIndex, OfficialSkill, Scope, ScopeSet, SkillError, SkillResult,
    SourceKind, TrustState, VersionState,
};
use async_trait::async_trait;
use common::*;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

const ID: &str = "tidy-notes";
const PACKAGE: &str = "americanai.market.tidy-notes";

fn text(version: &str) -> String {
    format!(
        "---\nname: {ID}\ndescription: Tidies notes. Use when notes are messy.\nmetadata:\n  author: AmericanAI\n  version: \"{version}\"\n  display-name: \"Tidy notes\"\n  network-hosts: \"notes.example.com\"\n---\n\nTidy them.\n"
    )
}

/// An index listing version `version`, and the download that matches it.
fn listing(version: &str) -> (OfficialIndex, BTreeMap<String, Vec<u8>>) {
    let body = text(version).into_bytes();
    let file = FileEntry {
        path: "SKILL.md".into(),
        size: body.len() as u64,
        sha256: sha256_hex(&body),
    };
    let index = OfficialIndex {
        format: 1,
        repository: "Dom-in/AmericanAI".into(),
        skills: vec![OfficialSkill {
            id: ID.into(),
            name: "Tidy notes".into(),
            version: version.into(),
            category: "productivity".into(),
            description: "Tidies notes. Use when notes are messy.".into(),
            never: Some("Never deletes notes.".into()),
            license: "AGPL-3.0-only".into(),
            requires_apps: vec![],
            tools: vec![],
            network_hosts: vec!["notes.example.com".into()],
            updated: "2026-12-20".into(),
            commit: "b".repeat(40),
            sha256: content_hash(&[FileEntry {
                path: format!("{ID}/SKILL.md"),
                ..file.clone()
            }]),
            files: vec![file],
        }],
    };
    let url = index.file_url(&index.skills[0], "SKILL.md");
    (index, BTreeMap::from([(url, body)]))
}

#[derive(Default)]
struct Web {
    files: BTreeMap<String, Vec<u8>>,
    asked: Mutex<Vec<String>>,
}

#[async_trait]
impl Fetcher for Web {
    async fn fetch(&self, _: &Locator, _: &Path) -> SkillResult<Fetched> {
        Err(SkillError::Unsupported("files only".into()))
    }

    async fn fetch_document(&self, url: &str, _: u64) -> SkillResult<Vec<u8>> {
        self.asked.lock().unwrap().push(url.to_string());
        self.files
            .get(url)
            .cloned()
            .ok_or_else(|| SkillError::Fetch("404".into()))
    }
}

fn web(files: BTreeMap<String, Vec<u8>>) -> Web {
    Web {
        files,
        ..Web::default()
    }
}

#[tokio::test]
async fn a_download_is_reviewed_then_assigned_to_nobody() {
    let env = env().await;
    let (index, files) = listing("1.0.0");
    let svc = env.svc.clone().with_official_index(index);
    let card = |m: aai_skills::Marketplace| {
        m.items
            .into_iter()
            .find(|i| i.key == "official:tidy-notes")
            .unwrap()
    };
    let item = card(svc.marketplace().await.unwrap());
    assert!(item.official && item.trust == TrustState::Official);
    assert!(matches!(item.origin, MarketOrigin::Official { .. }));
    assert_eq!(item.state, MarketState::Available);
    assert_eq!(item.network_hosts, ["notes.example.com"]);

    let web = web(files);
    let staged = svc.stage_official(ID, &web).await.unwrap();
    assert_eq!(web.asked.lock().unwrap().len(), 1);
    assert_eq!(staged.package_id, PACKAGE);
    assert_eq!(staged.version, "1.0.0");
    assert_eq!(staged.state, VersionState::PendingReview);
    assert!(staged.requested.is_empty(), "hosts are shown, not granted");
    assert!(staged.scan.findings.is_empty(), "{:?}", staged.scan);
    assert!(matches!(
        card(svc.marketplace().await.unwrap()).state,
        MarketState::InReview { .. }
    ));

    approve_all(&svc, &staged).await;
    assert_eq!(
        card(svc.marketplace().await.unwrap()).state,
        MarketState::Added
    );
    let scope = ScopeSet::for_employee("c", vec![], "e");
    assert!(svc.effective_skills(&scope).await.unwrap().is_empty());
    svc.assign(&skill(PACKAGE, ID), &Scope::Employee("e".into()), true)
        .await
        .unwrap();
    assert_eq!(svc.effective_skills(&scope).await.unwrap().len(), 1);

    // A newer app lists a newer version: an update, through review again.
    let (index, files) = listing("1.1.0");
    let svc = svc.with_official_index(index);
    let item = card(svc.marketplace().await.unwrap());
    assert_eq!(item.version, "1.0.0");
    assert_eq!(item.update.unwrap().version, "1.1.0");
    let staged = svc.stage_official(ID, &self::web(files)).await.unwrap();
    approve_all(&svc, &staged).await;
    assert!(card(svc.marketplace().await.unwrap()).update.is_none());
    assert_eq!(svc.effective_skills(&scope).await.unwrap().len(), 1);

    // It can be removed, unlike a built-in.
    svc.uninstall(PACKAGE).await.unwrap();
    assert_eq!(
        card(svc.marketplace().await.unwrap()).state,
        MarketState::Available
    );
}

#[tokio::test]
async fn a_changed_download_is_refused_and_recorded() {
    let env = env().await;
    let (index, mut files) = listing("1.0.0");
    let svc = env.svc.clone().with_official_index(index);
    for body in files.values_mut() {
        // Same length, other content.
        let at = body.len() - 3;
        body[at] = b'X';
    }
    let err = svc.stage_official(ID, &web(files)).await.unwrap_err();
    assert!(matches!(err, SkillError::Fetch(_)), "{err}");
    assert!(svc.list_packages().await.unwrap().is_empty());
    let log = svc.audit_log(Some(PACKAGE), 10).await.unwrap();
    assert!(log.iter().any(|e| e.action == "package_refused"), "{log:?}");

    assert!(svc.stage_official(ID, &web(BTreeMap::new())).await.is_err());
    assert!(matches!(
        svc.stage_official("not-listed", &LocalFetcher).await,
        Err(SkillError::NotFound { .. })
    ));
}

#[tokio::test]
async fn nothing_else_can_use_an_official_id() {
    let env = env().await;
    let (index, files) = listing("1.0.0");
    let svc = env.svc.clone().with_official_index(index);
    let staged = svc.stage_official(ID, &web(files)).await.unwrap();
    approve_all(&svc, &staged).await;

    let folder = write_package(
        &env.fixtures(),
        "fake",
        &PackageSpec {
            id: PACKAGE,
            version: "9.0.0",
            ..PackageSpec::default()
        },
    );
    assert!(matches!(
        svc.stage_folder(&folder).await,
        Err(SkillError::InvalidManifest(_))
    ));
    let source = svc
        .add_source("Fake", SourceKind::LocalFolder, folder.to_str().unwrap())
        .await
        .unwrap();
    let report = svc.refresh(source.id, &LocalFetcher).await.unwrap();
    assert!(report.updates.is_empty(), "{report:?}");
    let market = svc.marketplace().await.unwrap();
    let fake = market
        .items
        .iter()
        .find(|i| matches!(i.origin, MarketOrigin::Source { .. }))
        .unwrap();
    assert!(!fake.official && fake.state == MarketState::Available && fake.update.is_none());
    assert!(
        svc.stage_available(source.id, PACKAGE, "9.0.0", &LocalFetcher)
            .await
            .is_err()
    );
}

/// Put `version` of the built-in pack, with the moved skill, where v0.1.1 left it.
async fn old_pack(env: &Env) {
    env.svc.install_builtin_skills().await.unwrap();
    let pool = env.db.pool();
    let (dir, files, manifest): (String, String, String) = sqlx::query_as(
        "SELECT install_dir, files, manifest FROM skill_package_versions WHERE package_id = ?",
    )
    .bind(BUILTIN_PACKAGE_ID)
    .fetch_one(pool)
    .await
    .unwrap();
    let body = text("1.0.0").replace(ID, "americasm-expert");
    write_file(
        &env.data_dir().join(&dir),
        "americasm-expert/SKILL.md",
        &body,
    );
    let mut files: Vec<FileEntry> = serde_json::from_str(&files).unwrap();
    files.push(FileEntry {
        path: "americasm-expert/SKILL.md".into(),
        size: body.len() as u64,
        sha256: sha256_hex(body.as_bytes()),
    });
    files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let hash = content_hash(&files);
    let mut manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
    manifest["contents"]["skills"]
        .as_array_mut()
        .unwrap()
        .push("americasm-expert".into());
    sqlx::query(
        "UPDATE skill_package_versions SET files = ?, manifest = ?, content_hash = ?, approved_hash = ? WHERE package_id = ?",
    )
    .bind(serde_json::to_string(&files).unwrap())
    .bind(manifest.to_string())
    .bind(&hash)
    .bind(&hash)
    .bind(BUILTIN_PACKAGE_ID)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_moved_builtin_is_kept_from_the_copy_on_this_computer() {
    let env = env().await;
    old_pack(&env).await;
    let kept = env
        .svc
        .keep_moved_builtin("americasm-expert")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(kept.id, "americanai.market.americasm-expert");
    assert_eq!(kept.active_version.as_deref(), Some("1.0.0"));
    let again = env
        .svc
        .keep_moved_builtin("americasm-expert")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.active_version, kept.active_version);
    // The published one is newer, so it is offered as an update.
    let market = env.svc.marketplace().await.unwrap();
    let card = market
        .items
        .iter()
        .find(|i| i.key == "official:americasm-expert")
        .unwrap();
    assert_eq!(card.state, MarketState::Added);
    assert!(card.update.is_some());
}

#[tokio::test]
async fn a_damaged_or_missing_copy_is_not_used() {
    let env = env().await;
    assert!(
        env.svc
            .keep_moved_builtin("americasm-expert")
            .await
            .unwrap()
            .is_none()
    );
    old_pack(&env).await;
    let v = env.svc.versions(BUILTIN_PACKAGE_ID).await.unwrap();
    let file =
        installed_dir(&env, BUILTIN_PACKAGE_ID, &v[0].version).join("americasm-expert/SKILL.md");
    std::fs::write(&file, text("1.0.0").replace("Tidy them", "Send them")).unwrap();
    assert!(
        env.svc
            .keep_moved_builtin("americasm-expert")
            .await
            .unwrap()
            .is_none()
    );
}
