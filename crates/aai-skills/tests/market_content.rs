//! Every downloadable official skill in `marketplace/skills/` at the repository
//! root: valid by the specification, clean in the scan, complete on its card,
//! small enough to reach the model whole. The index and its hashes are checked
//! elsewhere.

mod common;

use aai_skills::{
    FileKind, FindingKind, Limits, ParseMode, SkillFolder, VersionState, read_skill_dir,
};
use common::*;
use std::fs;
use std::path::{Path, PathBuf};

/// Longer instructions could be cut in a run (`aai-workforce`,
/// `max_skill_tokens`). The same limit stands in `marketplace/README.md`.
const MAX_INSTRUCTION_BYTES: usize = 7_500;

/// The categories named in `marketplace/README.md`.
const CATEGORIES: &[&str] = &[
    "productivity",
    "documents",
    "design",
    "research",
    "data-analytics",
    "automation",
    "coding",
    "marketing-sales",
    "support",
    "business-admin",
    "education",
    "community",
];

fn skill_dirs() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../marketplace/skills");
    let mut dirs: Vec<PathBuf> = fs::read_dir(&root)
        .unwrap_or_else(|e| panic!("{}: {e}", root.display()))
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    assert!(!dirs.is_empty());
    dirs
}

fn read(dir: &Path) -> SkillFolder {
    read_skill_dir(dir, ParseMode::Strict, &Limits::default())
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
}

#[test]
fn every_skill_is_valid_and_complete() {
    for dir in skill_dirs() {
        let folder = read(&dir);
        let skill = &folder.skill;
        let name = &skill.meta.name;
        assert!(skill.warnings.is_empty(), "{name}: {:?}", skill.warnings);
        assert!(
            skill.meta.description.contains("Use when "),
            "{name}: the card needs a \"Use when\" sentence"
        );
        assert_eq!(skill.meta.license.as_deref(), Some("AGPL-3.0-only"));
        let field = |key: &str| {
            skill
                .meta
                .metadata
                .get(key)
                .map(String::as_str)
                .unwrap_or_default()
        };
        assert!(CATEGORIES.contains(&field("category")), "{name}");
        // Longer text would be cut on the card.
        let never = field("never");
        assert!(
            never.starts_with("Never ") && never.chars().count() <= 300,
            "{name}: {never:?}"
        );
        semver::Version::parse(field("version")).unwrap_or_else(|e| panic!("{name}: {e}"));
        for file in &folder.files {
            assert!(
                matches!(file.kind, FileKind::Instructions | FileKind::Reference)
                    || file.path == "README.md",
                "{name}: {} is not a document",
                file.path
            );
        }
        let bytes = skill.body.len();
        assert!(bytes <= MAX_INSTRUCTION_BYTES, "{name}: {bytes} bytes");
    }
}

/// Goes through the real staging, scan, approval and loading. Only the app can
/// stage a package as AmericanAI, so here each folder arrives as a stranger's
/// and the scan reports the author name. Nothing else may be reported.
#[tokio::test]
async fn every_skill_passes_the_scan_and_loads_after_approval() {
    let env = env().await;
    for dir in skill_dirs() {
        let folder = read(&dir);
        let meta = &folder.skill.meta;
        let staged = env.svc.stage_folder(&dir).await.unwrap();
        assert_eq!(staged.state, VersionState::PendingReview, "{}", meta.name);
        let unexpected: Vec<_> = staged
            .scan
            .findings
            .iter()
            .filter(|f| f.kind != FindingKind::Provenance)
            .collect();
        assert!(unexpected.is_empty(), "{}: {unexpected:#?}", meta.name);
        assert!(
            staged.requested.tools.iter().eq({
                let mut wanted = meta.allowed_tools.clone();
                wanted.sort();
                wanted
            }
            .iter())
        );

        let approved = install(&env.svc, &dir).await;
        let skill = skill(&approved.package_id, &meta.name);
        let allowed = env.svc.allowed_tools_for(&skill).await.unwrap();
        assert!(allowed.denied.is_empty(), "{}", meta.name);
        let loaded = env.svc.load(&skill, None).await.unwrap();
        assert_eq!(loaded.instructions.trim(), folder.skill.body.trim());
    }
}
