//! The Skills marketplace as the owner uses it: browse, add, and manage sources.
//!
//! Every change goes through the same gate as the rest of skills
//! (`package.install`, authorised and recorded in the audit trail before it
//! is applied; a refused change is recorded as failed):
//!
//! - **Adding a built-in skill** switches it on for everyone (a global
//!   assignment). Built-ins are first-party and already approved.
//! - **Adding an official skill** downloads it and puts it in review
//!   (`skill_official`). Adding it to a company or employee comes after that.
//! - **Adding a source's package** fetches it, scans it and puts it in review.
//!   Nothing is approved here: the owner approves it on the review screen.
//! - **Sources** are added and removed by the owner. None is configured by
//!   default; [`SUGGESTED_SKILL_SOURCES`] are only offered.

use super::skill_fetch::{SkillSourceFetcher, allowed_hosts, github_archive_url, is_network};
use super::skills::AssignScope;
use crate::AppCore;
use aai_core::{CoreError, CoreResult};
use aai_security::{Actor, Resource};
use aai_skills::{
    BUILTIN_PACKAGE_ID, Fetcher, LocalFetcher, Locator, MarketOrigin, Marketplace, RefreshReport,
    Review, Source, SourceId, SourceKind,
};
use serde::Serialize;
use serde_json::json;

/// A public skill repository the owner may choose to add. Third-party:
/// listed here only, never added or enabled by the app itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SuggestedSource {
    pub name: &'static str,
    pub kind: SourceKind,
    pub location: &'static str,
    /// SPDX id of the repository's licence, as GitHub reports it.
    pub license: &'static str,
    pub publisher: &'static str,
}

/// Checked with `gh api repos/<owner>/<repo>` on 2026-12-19: public, not
/// archived, licence as stated, skills in the Agent Skills layout
/// (`skills/<name>/SKILL.md`). Repositories whose licence GitHub could not
/// identify were left out. Everything from them is reviewed like any other
/// third-party package.
pub const SUGGESTED_SKILL_SOURCES: &[SuggestedSource] = &[SuggestedSource {
    name: "Superpowers (obra)",
    kind: SourceKind::Git,
    location: "https://github.com/obra/superpowers",
    license: "MIT",
    publisher: "Jesse Vincent (obra)",
}];

/// What adding a card did.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MarketAdd {
    /// A built-in skill was switched on for everyone.
    Enabled { skill: String },
    /// An official skill or a source's package was fetched and waits for review.
    InReview { review: Box<Review> },
}

fn source_resource(location: &str) -> Resource {
    Resource::Package {
        name: format!("skill source {location}"),
    }
}

impl AppCore {
    /// The Skills tab: built-ins, what enabled sources offer, and the sources.
    pub async fn skill_marketplace(&self) -> CoreResult<Marketplace> {
        Ok(self.skills.marketplace().await?)
    }

    pub fn skill_suggested_sources(&self) -> Vec<SuggestedSource> {
        SUGGESTED_SKILL_SOURCES.to_vec()
    }

    /// Add a place to look for skills. Nothing is fetched until it is refreshed.
    pub async fn skill_source_add(
        &self,
        actor: &Actor,
        name: &str,
        kind: SourceKind,
        location: &str,
    ) -> CoreResult<Source> {
        let location = location.trim().trim_matches('"');
        match kind {
            SourceKind::Git => {
                github_archive_url(location, None).map_err(CoreError::Invalid)?;
            }
            SourceKind::HttpIndex => {
                if !location.starts_with("https://") || allowed_hosts(location).is_empty() {
                    return Err(CoreError::Invalid(
                        "an index source is an https:// URL of an index.json".into(),
                    ));
                }
            }
            SourceKind::LocalFolder | SourceKind::Archive => {
                if !std::path::Path::new(location).is_absolute() {
                    return Err(CoreError::Invalid(
                        "give the full path of the folder or .zip file".into(),
                    ));
                }
            }
        }
        let resource = source_resource(location);
        self.authorise_skills(
            actor,
            &resource,
            "source_add",
            json!({ "name": name, "kind": kind, "location": location }),
        )
        .await?;
        let r = self
            .skills
            .add_source(name, kind, location)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "source_add", &r)
            .await;
        r
    }

    /// Forget a source. Packages installed from it stay installed.
    pub async fn skill_source_remove(&self, actor: &Actor, id: SourceId) -> CoreResult<()> {
        let source = self.skills.source(id).await?;
        let resource = source_resource(&source.location);
        self.authorise_skills(
            actor,
            &resource,
            "source_remove",
            json!({ "source_id": id, "name": source.name }),
        )
        .await?;
        let r = self.skills.remove_source(id).await.map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "source_remove", &r)
            .await;
        r
    }

    pub async fn skill_source_set_enabled(
        &self,
        actor: &Actor,
        id: SourceId,
        enabled: bool,
    ) -> CoreResult<Source> {
        let source = self.skills.source(id).await?;
        let resource = source_resource(&source.location);
        let change = if enabled {
            "source_enable"
        } else {
            "source_disable"
        };
        self.authorise_skills(actor, &resource, change, json!({ "source_id": id }))
            .await?;
        let r = self
            .skills
            .set_source_enabled(id, enabled)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, change, &r).await;
        r
    }

    /// Ask a source what it offers. Lists only; installs nothing.
    pub async fn skill_source_refresh(
        &self,
        actor: &Actor,
        id: SourceId,
    ) -> CoreResult<RefreshReport> {
        let source = self.skills.source(id).await?;
        let resource = source_resource(&source.location);
        self.authorise_skills(
            actor,
            &resource,
            "source_refresh",
            json!({ "source_id": id }),
        )
        .await?;
        let fetcher = self.fetcher_for(&source)?;
        let r = self
            .skills
            .refresh(id, fetcher.as_ref())
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "source_refresh", &r)
            .await;
        let mut report = r?;
        // Say now, not on "Add", which listed archives this source may not download.
        let hosts = allowed_hosts(&source.location);
        for l in &report.available {
            if let Locator::Http { url, .. } = &l.locator
                && !allowed_hosts(url)
                    .first()
                    .is_some_and(|h| hosts.contains(h))
            {
                report.problems.push(format!(
                    "{} {}: its archive is on another host than this source and will be refused",
                    l.package_id, l.version
                ));
            }
        }
        Ok(report)
    }

    /// Add a card: switch a built-in skill on for everyone, or fetch an
    /// official skill or a source's package into review.
    pub async fn skill_market_add(&self, actor: &Actor, key: &str) -> CoreResult<MarketAdd> {
        let market = self.skills.marketplace().await?;
        let item = market
            .items
            .into_iter()
            .find(|i| i.key == key)
            .ok_or_else(|| CoreError::NotFound {
                entity: "marketplace skill",
                id: key.to_string(),
            })?;
        match item.origin {
            MarketOrigin::BuiltIn => {
                let skill = item.skill.unwrap_or_default();
                self.skill_assign(actor, BUILTIN_PACKAGE_ID, &skill, AssignScope::Global, true)
                    .await?;
                Ok(MarketAdd::Enabled { skill })
            }
            MarketOrigin::Official { .. } => {
                let skill = item.skill.unwrap_or_default();
                Ok(MarketAdd::InReview {
                    review: Box::new(self.skill_official_download(actor, &skill).await?),
                })
            }
            MarketOrigin::Source { source_id, .. } => {
                let source = self.skills.source(source_id).await?;
                let resource = Resource::Package {
                    name: item.package_id.clone(),
                };
                self.authorise_skills(
                    actor,
                    &resource,
                    "stage",
                    json!({ "source_id": source_id, "version": item.version }),
                )
                .await?;
                let fetcher = self.fetcher_for(&source)?;
                let r = self
                    .skills
                    .stage_available(source_id, &item.package_id, &item.version, fetcher.as_ref())
                    .await
                    .map_err(CoreError::from);
                self.audit_skill_failure(actor, &resource, "stage", &r)
                    .await;
                let v = r?;
                Ok(MarketAdd::InReview {
                    review: Box::new(self.skill_review(&v.package_id, &v.version).await?),
                })
            }
        }
    }

    /// Switch a built-in skill off for everyone (an explicit "off", so it stays off).
    pub async fn skill_market_remove_builtin(&self, actor: &Actor, skill: &str) -> CoreResult<()> {
        self.skill_assign(actor, BUILTIN_PACKAGE_ID, skill, AssignScope::Global, false)
            .await?;
        Ok(())
    }

    /// Switch every built-in skill on for everyone: the "AmericanAI Essentials"
    /// pack. Each one is its own authorised, audited assignment. Returns the
    /// skills that were switched on.
    pub async fn skill_essentials_add(&self, actor: &Actor) -> CoreResult<Vec<String>> {
        let market = self.skills.marketplace().await?;
        let mut added = Vec::new();
        for item in market.items {
            if item.origin != MarketOrigin::BuiltIn || item.state == aai_skills::MarketState::Added
            {
                continue;
            }
            let Some(skill) = item.skill else { continue };
            self.skill_assign(actor, BUILTIN_PACKAGE_ID, &skill, AssignScope::Global, true)
                .await?;
            added.push(skill);
        }
        Ok(added)
    }

    fn fetcher_for(&self, source: &Source) -> CoreResult<Box<dyn Fetcher>> {
        if !is_network(source.kind) {
            return Ok(Box::new(LocalFetcher));
        }
        let fetcher = SkillSourceFetcher::for_source(source, self.skills.limits().clone())?;
        Ok(Box::new(fetcher))
    }
}
