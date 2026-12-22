//! The Skills marketplace: index details, Agent Skills repositories, checksums,
//! updates that widen permissions, built-ins, the official badge and the empty state.

mod common;

use aai_skills::{
    BUILTIN_DEFAULT_ON, BUILTIN_FEATURED, Fetched, Fetcher, FindingKind, LocalFetcher, Locator,
    MarketOrigin, MarketState, Scope, Severity, SkillError, SkillResult, SourceKind, TrustState,
    VersionState,
};
use async_trait::async_trait;
use common::*;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Stands in for the application's network fetcher.
#[derive(Default)]
struct FakeNet {
    documents: HashMap<String, Vec<u8>>,
    archives: HashMap<String, PathBuf>,
    repos: HashMap<String, PathBuf>,
}

#[async_trait]
impl Fetcher for FakeNet {
    async fn fetch(&self, locator: &Locator, scratch: &Path) -> SkillResult<Fetched> {
        match locator {
            Locator::Http { url, .. } => {
                let src = self
                    .archives
                    .get(url)
                    .ok_or_else(|| SkillError::Fetch(format!("404 {url}")))?;
                let target = scratch.join("download.zip");
                fs::copy(src, &target).map_err(|e| SkillError::Fetch(e.to_string()))?;
                Ok(Fetched::Archive(target))
            }
            Locator::Git { url, .. } => self
                .repos
                .get(url)
                .map(|p| Fetched::Folder(p.clone()))
                .ok_or_else(|| SkillError::Fetch(format!("no repo {url}"))),
            other => LocalFetcher.fetch(other, scratch).await,
        }
    }

    async fn fetch_document(&self, url: &str, _max: u64) -> SkillResult<Vec<u8>> {
        self.documents
            .get(url)
            .cloned()
            .ok_or_else(|| SkillError::Fetch(format!("404 {url}")))
    }
}

fn sha256_of(path: &Path) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(fs::read(path).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

const INDEX: &str = "https://skills.example.com/index.json";

fn zipped(env: &Env, dir: &str, spec: &PackageSpec<'_>) -> PathBuf {
    let folder = write_package(&env.fixtures(), dir, spec);
    let zip = env.fixtures().join(format!("{dir}.zip"));
    zip_folder(&folder, &zip, &[]);
    zip
}

#[tokio::test]
async fn index_details_are_read_and_bad_entries_reported() {
    let env = env().await;
    let zip = zipped(&env, "a", &PackageSpec::default());
    let index = serde_json::json!({ "format": 1, "packages": [
        { "id": "acme.tools", "name": "Acme tools", "version": "1.0.0", "publisher": "Acme Ltd",
          "description": "Review helpers. Use when reviewing code. More.",
          "url": "a.zip", "sha256": sha256_of(&zip), "category": "Data & Analytics",
          "publisher_key": "AB".repeat(32), "permissions": { "tools": ["fs.read"], "network_hosts": ["api.example.com"] },
          "network_hosts": ["api.example.com", "bad/host"], "requires_apps": ["github"], "updated": "2026-12-01",
          "never": "Never deletes files." },
        { "id": "acme.odd", "name": "Odd", "version": "1.0.0", "url": "b.zip", "sha256": "0".repeat(64),
          "permissions": { "wings": true } }
    ]});
    let mut net = FakeNet::default();
    net.documents
        .insert(INDEX.into(), serde_json::to_vec(&index).unwrap());
    let source = env
        .svc
        .add_source("Acme", SourceKind::HttpIndex, INDEX)
        .await
        .unwrap();
    let report = env.svc.refresh(source.id, &net).await.unwrap();
    assert_eq!(report.available.len(), 2);
    let listed = |id: &str| {
        &report
            .available
            .iter()
            .find(|p| p.package_id == id)
            .unwrap()
            .details
    };
    let d = listed("acme.tools");
    assert_eq!(d.category, "data-analytics");
    assert_eq!(d.network_hosts, ["api.example.com"]);
    assert_eq!(d.requires_apps, ["github"]);
    assert_eq!(d.publisher_key.as_deref(), Some("ab".repeat(32).as_str()));
    assert!(d.permissions.as_ref().unwrap().tools.contains("fs.read"));
    assert_eq!(d.never.as_deref(), Some("Never deletes files."));
    assert!(listed("acme.odd").permissions.is_none());
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.contains("permissions are not valid")),
        "{:?}",
        report.problems
    );

    let market = env.svc.marketplace().await.unwrap();
    let item = market
        .items
        .iter()
        .find(|i| i.package_id == "acme.tools")
        .unwrap();
    assert_eq!(item.summary, "Use when reviewing code.");
    assert!(!item.official && !item.featured);
    assert_eq!(item.state, MarketState::Available);
    assert!(matches!(item.trust, TrustState::NotChecked { .. }));
}

#[tokio::test]
async fn a_hash_mismatch_is_refused() {
    let env = env().await;
    let zip = zipped(&env, "a", &PackageSpec::default());
    let index = serde_json::json!({ "format": 1, "packages": [
        { "id": "acme.tools", "name": "Acme", "version": "1.0.0", "url": "a.zip", "sha256": "1".repeat(64) }
    ]});
    let mut net = FakeNet::default();
    net.documents
        .insert(INDEX.into(), serde_json::to_vec(&index).unwrap());
    net.archives
        .insert("https://skills.example.com/a.zip".into(), zip);
    let source = env
        .svc
        .add_source("Acme", SourceKind::HttpIndex, INDEX)
        .await
        .unwrap();
    env.svc.refresh(source.id, &net).await.unwrap();
    let err = env
        .svc
        .stage_available(source.id, "acme.tools", "1.0.0", &net)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("checksum"), "{err}");
    assert!(env.svc.list_packages().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_skills_repository_is_walked_to_its_skill_folders() {
    let env = env().await;
    let repo = env.fixtures().join("repo");
    write_file(&repo, "README.md", "# Skills\n");
    write_skill(
        &repo.join("skills"),
        "alpha",
        "Use when alpha.",
        "metadata:\n  category: design\n",
        "Alpha.",
    );
    write_skill(
        &repo.join("skills/writing"),
        "beta",
        "Use when beta.",
        "",
        "Beta.",
    );
    write_skill(
        &repo.join(".github"),
        "hidden",
        "Use when hidden.",
        "",
        "No.",
    );
    write_skill(
        &repo.join("a/b/c/d"),
        "too-deep",
        "Use when deep.",
        "",
        "No.",
    );
    let url = "https://github.com/acme/skills";
    let mut net = FakeNet::default();
    net.repos.insert(url.into(), repo);
    let source = env
        .svc
        .add_source("Acme", SourceKind::Git, url)
        .await
        .unwrap();
    let report = env.svc.refresh(source.id, &net).await.unwrap();
    let mut found: Vec<(String, Option<String>)> = report
        .available
        .iter()
        .map(|l| {
            let sub = match &l.locator {
                Locator::Git { subdir, .. } => subdir.clone(),
                _ => None,
            };
            (l.name.clone(), sub)
        })
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            ("alpha".to_string(), Some("skills/alpha".to_string())),
            ("beta".to_string(), Some("skills/writing/beta".to_string())),
        ]
    );
    assert_eq!(report.available[0].details.category, "design");
    assert_eq!(
        report.available[0].details.signature,
        Some(aai_skills::SignatureState::Unsigned)
    );
    let staged = env
        .svc
        .stage_available(
            source.id,
            &report.available[1].package_id,
            &report.available[1].version,
            &net,
        )
        .await
        .unwrap();
    assert_eq!(staged.state, VersionState::PendingReview);
}

#[tokio::test]
async fn an_update_that_widens_permissions_needs_approval_again() {
    let env = env().await;
    let v1 = zipped(&env, "v1", &PackageSpec::default());
    let v2 = zipped(
        &env,
        "v2",
        &PackageSpec {
            version: "1.1.0",
            permissions: "network_hosts = [\"api.example.com\"]",
            ..PackageSpec::default()
        },
    );
    let mut net = FakeNet::default();
    let index = |entries: serde_json::Value| {
        serde_json::to_vec(&serde_json::json!({ "format": 1, "packages": entries })).unwrap()
    };
    net.documents.insert(
        INDEX.into(),
        index(serde_json::json!([{ "id": "acme.tools", "name": "Acme", "version": "1.0.0", "url": "v1.zip", "sha256": sha256_of(&v1) }])),
    );
    net.archives
        .insert("https://skills.example.com/v1.zip".into(), v1);
    net.archives
        .insert("https://skills.example.com/v2.zip".into(), v2.clone());
    let source = env
        .svc
        .add_source("Acme", SourceKind::HttpIndex, INDEX)
        .await
        .unwrap();
    env.svc.refresh(source.id, &net).await.unwrap();
    let staged = env
        .svc
        .stage_available(source.id, "acme.tools", "1.0.0", &net)
        .await
        .unwrap();
    approve_all(&env.svc, &staged).await;

    net.documents.insert(
        INDEX.into(),
        index(serde_json::json!([{ "id": "acme.tools", "name": "Acme", "version": "1.1.0", "url": "v2.zip",
            "sha256": sha256_of(&v2), "network_hosts": ["api.example.com"] }])),
    );
    env.svc.refresh(source.id, &net).await.unwrap();
    let market = env.svc.marketplace().await.unwrap();
    let item = market
        .items
        .iter()
        .find(|i| i.package_id == "acme.tools")
        .unwrap();
    assert_eq!(item.state, MarketState::Added);
    assert_eq!(
        item.update.as_ref().unwrap().hosts_added,
        ["api.example.com"]
    );

    let pending = env
        .svc
        .stage_available(source.id, "acme.tools", "1.1.0", &net)
        .await
        .unwrap();
    assert_eq!(pending.state, VersionState::PendingReview);
    let diff = pending.diff.clone().unwrap();
    assert!(diff.widens_permissions());
    assert!(
        diff.permissions_added
            .network_hosts
            .contains("api.example.com")
    );
    // The approved version keeps working until the owner approves the new one.
    let pkg = env.svc.package("acme.tools").await.unwrap();
    assert_eq!(pkg.active_version.as_deref(), Some("1.0.0"));
    let market = env.svc.marketplace().await.unwrap();
    let item = market
        .items
        .iter()
        .find(|i| i.package_id == "acme.tools")
        .unwrap();
    assert_eq!(
        item.state,
        MarketState::InReview {
            version: "1.1.0".into()
        }
    );
    assert!(item.pending_diff.as_ref().unwrap().widens_permissions());
}

#[tokio::test]
async fn builtins_are_official_featured_and_only_some_are_on_by_default() {
    let env = env().await;
    env.svc.install_builtin_skills().await.unwrap();
    let market = env.svc.marketplace().await.unwrap();
    let builtins: Vec<_> = market
        .items
        .iter()
        .filter(|i| i.origin == MarketOrigin::BuiltIn)
        .collect();
    assert!(builtins.len() >= 30, "{}", builtins.len());
    assert_eq!(market.essentials.skills.len(), builtins.len());
    assert_eq!(market.essentials.added, BUILTIN_DEFAULT_ON.len());
    for i in &builtins {
        assert!(i.official && i.publisher == "AmericanAI" && i.trust == TrustState::Official);
        assert_ne!(i.category, "other", "{} has no category", i.key);
        assert!(!i.summary.is_empty());
        let on = BUILTIN_DEFAULT_ON.contains(&i.skill.as_deref().unwrap());
        assert_eq!(i.state == MarketState::Added, on, "{}", i.key);
        assert_eq!(
            i.featured,
            BUILTIN_FEATURED.contains(&i.skill.as_deref().unwrap())
        );
    }
    let release = builtins
        .iter()
        .find(|i| i.skill.as_deref() == Some("release-notes"))
        .unwrap();
    assert_eq!(release.requires_apps, ["github"]);
    assert!(release.never.as_deref().unwrap().starts_with("Never"));

    // Adding a built-in is a global assignment.
    let meeting = aai_skills::SkillRef::new(aai_skills::BUILTIN_PACKAGE_ID, "meeting-actions");
    env.svc
        .assign(&meeting, &Scope::Global, true)
        .await
        .unwrap();
    let market = env.svc.marketplace().await.unwrap();
    assert_eq!(market.essentials.added, BUILTIN_DEFAULT_ON.len() + 1);
}

#[tokio::test]
async fn a_third_party_package_named_americanai_is_not_official() {
    let env = env().await;
    let folder = write_package(
        &env.fixtures(),
        "fake",
        &PackageSpec {
            id: "acme.official-looking",
            publisher: "American AI", // rebrand:keep: the old name is still first-party
            ..PackageSpec::default()
        },
    );
    let source = env
        .svc
        .add_source(
            "Lookalike",
            SourceKind::LocalFolder,
            folder.to_str().unwrap(),
        )
        .await
        .unwrap();
    env.svc.refresh(source.id, &LocalFetcher).await.unwrap();
    let market = env.svc.marketplace().await.unwrap();
    let item = market
        .items
        .iter()
        .find(|i| i.package_id == "acme.official-looking")
        .unwrap();
    assert!(!item.official && item.impersonation && !item.featured);
    assert_ne!(item.trust, TrustState::Official);

    let staged = env
        .svc
        .stage_available(source.id, "acme.official-looking", "1.0.0", &LocalFetcher)
        .await
        .unwrap();
    assert!(
        staged
            .scan
            .findings
            .iter()
            .any(|f| f.kind == FindingKind::Provenance
                && f.severity == Severity::High
                && f.message.contains("AmericanAI")),
        "{:#?}",
        staged.scan.findings
    );
    let market = env.svc.marketplace().await.unwrap();
    let item = market
        .items
        .iter()
        .find(|i| i.package_id == "acme.official-looking")
        .unwrap();
    assert!(!item.official);
}

#[tokio::test]
async fn the_marketplace_before_anything_is_installed() {
    let env = env().await;
    let market = env.svc.marketplace().await.unwrap();
    assert!(market.sources.is_empty());
    // Only what the app can download itself, and none of it is there yet.
    assert_eq!(market.items.len(), env.svc.official_index().skills.len());
    assert!(market.items.iter().all(|i| {
        matches!(i.origin, MarketOrigin::Official { .. }) && i.state == MarketState::Available
    }));
    assert_eq!(market.essentials.added, 0);
    assert!(market.essentials.skills.is_empty());
}
