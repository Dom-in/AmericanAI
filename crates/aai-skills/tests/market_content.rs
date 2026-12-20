//! Every downloadable official skill in `marketplace/skills/` at the repository
//! root goes through staging, scan, approval and loading. The rules for a
//! folder and the index are checked in `official_index.rs`.

mod common;

use aai_skills::{FindingKind, Limits, ParseMode, SkillFolder, VersionState, read_skill_dir};
use common::*;
use std::fs;
use std::path::{Path, PathBuf};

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
