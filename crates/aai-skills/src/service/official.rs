//! Official skills that are downloaded on request (see [`crate::official`]).
//!
//! They use the same pipeline as every package: staged, scanned, held for the
//! owner's review, approved by its content hash. Two things differ. The
//! download must match the index inside this app, file by file and as a whole.
//! And because it does, the package gets a reserved `americanai.market.` id,
//! which is what marks it as official everywhere else.

use super::SkillService;
use super::builtin::BUILTIN_PACKAGE_ID;
use super::install::StageOptions;
use super::market::{
    MarketItem, MarketOrigin, MarketState, MarketUpdate, OFFICIAL_PUBLISHER, TrustState,
};
use crate::error::{SkillError, SkillResult};
use crate::fetch::{Fetched, Fetcher};
use crate::inventory::sha256_hex;
use crate::manifest::Permissions;
use crate::market::{display_name, use_when};
use crate::model::{Approval, Package, PackageVersion, VersionState};
use crate::official::{OfficialIndex, OfficialSkill, official_package_id};
use crate::paths::resolve_within;
use crate::prepare::{Prepared, offers_update};
use semver::Version;
use serde_json::json;
use std::sync::Arc;

/// Recorded as the approver of a skill kept from an earlier built-in pack.
const MOVED_APPROVER: &str = "americanai (kept from the built-in skills)";

/// What a staged official package must be.
#[derive(Debug, Clone)]
pub(crate) struct OfficialPackage {
    /// The skill's name.
    pub skill: String,
    /// Version and content hash from the index. `None` only for a copy of a
    /// skill that an earlier version of this app installed from its binary.
    pub listed: Option<(String, String)>,
}

impl OfficialPackage {
    /// Check a prepared skill folder and give it its official identity.
    pub(crate) fn apply(&self, p: &mut Prepared) -> SkillResult<()> {
        let refuse = |why: &str| {
            Err(SkillError::Fetch(format!(
                "{} is not the skill this app lists: {why}",
                self.skill
            )))
        };
        let [(_, parsed)] = p.skills.as_slice() else {
            return refuse("it holds more than one skill");
        };
        if !p.inferred || parsed.meta.name != self.skill {
            return refuse("it holds something else");
        }
        let version = parsed.meta.metadata.get("version");
        let Some(version) = version.filter(|v| Version::parse(v).is_ok()).cloned() else {
            return refuse("it has no version");
        };
        if let Some((listed_version, hash)) = &self.listed {
            if *hash != p.content_hash {
                return refuse("its content differs");
            }
            if *listed_version != version {
                return refuse("its version differs");
            }
        }
        p.manifest.name = display_name(&self.skill, &parsed.meta.metadata);
        p.manifest.id = official_package_id(&self.skill);
        p.manifest.version = version;
        p.manifest.publisher = OFFICIAL_PUBLISHER.to_string();
        // Like the built-in skills, official ones are not confined to a host
        // list: the employee's own rules apply. So hosts are shown on the card
        // and not offered as a permission that would mean nothing.
        p.manifest.permissions.network_hosts.clear();
        Ok(())
    }
}

impl SkillService {
    /// Use another index than the one in this build (tests).
    pub fn with_official_index(mut self, index: OfficialIndex) -> Self {
        self.official = Arc::new(index);
        self
    }

    /// The official skills that can be downloaded.
    pub fn official_index(&self) -> &OfficialIndex {
        &self.official
    }

    /// Download an official skill and put it in review. Every file must have
    /// the size and hash the index lists, and so must the whole package.
    pub async fn stage_official(
        &self,
        skill: &str,
        fetcher: &dyn Fetcher,
    ) -> SkillResult<PackageVersion> {
        let entry = self
            .official
            .get(skill)
            .ok_or_else(|| SkillError::not_found("official skill", skill))?;
        let scratch = self.new_scratch()?;
        let result = async {
            let folder = scratch.join(&entry.id);
            for file in &entry.files {
                let url = self.official.file_url(entry, &file.path);
                let bytes = fetcher.fetch_document(&url, file.size).await?;
                let got = sha256_hex(&bytes);
                if bytes.len() as u64 != file.size || got != file.sha256 {
                    let why = format!(
                        "{} of {} is not the file this app lists, so it was not added",
                        file.path, entry.name
                    );
                    self.record(
                        "package_refused",
                        Some(&entry.package_id()),
                        Some(&entry.version),
                        why.clone(),
                        json!({ "origin": url, "expected": file.sha256, "got": got }),
                    )
                    .await?;
                    return Err(SkillError::Fetch(why));
                }
                let target = folder.join(&file.path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| SkillError::io("saving the download", e))?;
                }
                std::fs::write(&target, bytes)
                    .map_err(|e| SkillError::io("saving the download", e))?;
            }
            let opts = StageOptions {
                origin: self.official.page_url(entry),
                official: Some(OfficialPackage {
                    skill: entry.id.clone(),
                    listed: Some((entry.version.clone(), entry.sha256.clone())),
                }),
                ..StageOptions::default()
            };
            self.stage_fetched(Fetched::Folder(folder), opts).await
        }
        .await;
        self.discard_scratch(&scratch);
        result
    }

    /// Keep a skill that was built in and has moved to the marketplace, for an
    /// installation that has it: the intact copy in an earlier built-in pack
    /// becomes the official marketplace package, approved as it already was.
    /// Nothing is downloaded. `None`: there is no intact copy on this computer.
    pub async fn keep_moved_builtin(&self, skill: &str) -> SkillResult<Option<Package>> {
        let id = official_package_id(skill);
        if let Some(have) = self.store.package(&id).await?
            && have.active_version.is_some()
        {
            return Ok(Some(self.package(&id).await?));
        }
        match self.store.package(BUILTIN_PACKAGE_ID).await? {
            Some(pack) if pack.first_party => {}
            _ => return Ok(None),
        }
        let mut versions = self.store.versions(BUILTIN_PACKAGE_ID).await?;
        versions.sort_by_key(|r| std::cmp::Reverse(r.version.approved_at));
        for row in versions {
            let v = &row.version;
            let usable = matches!(v.state, VersionState::Approved | VersionState::Superseded)
                && v.manifest.contents.skills.iter().any(|s| s == skill);
            let Some(hash) = v.approved_hash.as_deref().filter(|_| usable) else {
                continue;
            };
            if let Err(reason) = self.check_integrity(&row, hash).await? {
                tracing::warn!(version = %v.version, %reason, "an earlier built-in pack was changed on disk; not used");
                continue;
            }
            let folder = resolve_within(&self.abs(&row.install_dir), skill)?;
            let opts = StageOptions {
                origin: format!("the built-in skills {}", v.version),
                official: Some(OfficialPackage {
                    skill: skill.to_string(),
                    listed: None,
                }),
                ..StageOptions::default()
            };
            let staged = self.stage_fetched(Fetched::Folder(folder), opts).await?;
            let approval = Approval {
                content_hash: staged.content_hash.clone(),
                granted: staged.requested.clone(),
                approved_by: MOVED_APPROVER.to_string(),
                acknowledge_findings: false,
            };
            self.approve(&id, &staged.version, approval).await?;
            return Ok(Some(self.package(&id).await?));
        }
        Ok(None)
    }

    /// A card for every official skill in the index.
    pub(super) async fn official_items(&self) -> SkillResult<Vec<MarketItem>> {
        let mut out = Vec::new();
        for entry in &self.official.skills {
            out.push(self.official_item(entry).await?);
        }
        Ok(out)
    }

    async fn official_item(&self, entry: &OfficialSkill) -> SkillResult<MarketItem> {
        let id = entry.package_id();
        let package = self.store.package(&id).await?;
        let versions = match &package {
            Some(_) => self.versions(&id).await?,
            None => Vec::new(),
        };
        let active = package
            .as_ref()
            .and_then(|p| p.active_version.as_ref())
            .and_then(|a| versions.iter().find(|v| &v.version == a))
            .filter(|v| v.state == VersionState::Approved);
        let pending = versions
            .iter()
            .find(|v| v.state == VersionState::PendingReview);
        let mut permissions = Permissions::none();
        permissions.tools = entry.tools.iter().cloned().collect();
        let update = active
            .filter(|a| offers_update(&a.version, &entry.version))
            .map(|a| MarketUpdate {
                version: entry.version.clone(),
                permissions_added: Some(permissions.minus(&a.requested)),
                hosts_added: Vec::new(),
            });
        Ok(MarketItem {
            key: format!("official:{}", entry.id),
            package_id: id,
            skill: Some(entry.id.clone()),
            name: entry.name.clone(),
            summary: use_when(&entry.description),
            summaries: crate::market::first_party_summaries(
                &entry.id,
                &use_when(&entry.description),
            ),
            description: entry.description.clone(),
            category: entry.category.clone(),
            publisher: OFFICIAL_PUBLISHER.to_string(),
            official: true,
            impersonation: false,
            featured: false,
            never: entry.never.clone(),
            requires_apps: entry.requires_apps.clone(),
            permissions: Some(permissions),
            network_hosts: entry.network_hosts.clone(),
            skills: vec![entry.id.clone()],
            agents: Vec::new(),
            version: active.map_or_else(|| entry.version.clone(), |a| a.version.clone()),
            updated: Some(entry.updated.clone()),
            origin: MarketOrigin::Official {
                url: self.official.page_url(entry),
            },
            trust: TrustState::Official,
            state: match (pending, active) {
                (Some(p), _) => MarketState::InReview {
                    version: p.version.clone(),
                },
                (None, Some(_)) => MarketState::Added,
                (None, None) => MarketState::Available,
            },
            update,
            pending_diff: pending.and_then(|p| p.diff.clone()),
        })
    }
}
