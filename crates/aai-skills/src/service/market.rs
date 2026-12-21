//! The Skills marketplace: built-in skills and what the owner's sources offer,
//! as cards.
//!
//! This is a read-only view over the existing pipeline. Adding a built-in
//! skill is an assignment; adding a source's package is
//! [`stage_available`](SkillService::stage_available), which ends in the
//! usual human review. Nothing here installs, approves or assigns anything.
//!
//! "Official" means one thing: the skill is built in, or its content matches
//! the index of official downloads inside this app. No source listing, manifest or publisher name can
//! earn it, and a third-party package that uses the AmericanAI name is
//! marked as an impersonation instead (see also the scan).

use super::SkillService;
use super::builtin::{BUILTIN_FEATURED, BUILTIN_PACKAGE_ID};
use crate::error::SkillResult;
use crate::fetch::{AvailablePackage, Source};
use crate::manifest::{FIRST_PARTY_PREFIX, Permissions};
use crate::market::{
    OTHER_CATEGORY, category_of, claims_first_party, display_name, first_party_summaries,
    skill_network_hosts, skill_never, skill_required_apps, use_when,
};
use crate::model::{PackageDiff, PackageVersion, Scope, SourceId, VersionState};
use crate::signature::{
    PublisherVerification, SignatureRecord, SignatureState, TrustedPublisher,
    publisher_verification,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Publisher shown for built-in skills.
pub const OFFICIAL_PUBLISHER: &str = "AmericanAI";

/// Who stands behind a card, as far as this app can tell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TrustState {
    /// Built into AmericanAI, or matching its list of official downloads.
    Official,
    /// A valid signature from a key the owner trusts; `publisher` is the owner's name for the key.
    Trusted {
        publisher: String,
    },
    /// A valid signature from a key the owner has not marked as trusted.
    UnknownKey {
        public_key: Option<String>,
    },
    Unsigned,
    /// A signature that does not verify.
    Invalid {
        reason: String,
    },
    /// Listed by an index and not downloaded yet: the signature is checked when it is added.
    NotChecked {
        publisher_key: Option<String>,
    },
}

/// Where a card comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MarketOrigin {
    BuiltIn,
    /// An official skill, downloaded on request. `url`: where its files can be read.
    Official {
        url: String,
    },
    Source {
        source_id: SourceId,
        name: String,
        location: String,
    },
}

/// Whether the owner has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum MarketState {
    Available,
    /// Fetched and waiting for the owner's review.
    InReview {
        version: String,
    },
    /// Built-in: switched on for everyone. Third-party: approved and installed.
    Added,
}

/// A newer version a source offers for something installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketUpdate {
    pub version: String,
    /// What the listing says the new version requests beyond the installed
    /// one. `None` when the listing does not say; the review shows the truth.
    pub permissions_added: Option<Permissions>,
    /// Hosts the listing names that the installed version did not.
    pub hosts_added: Vec<String>,
}

/// One card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketItem {
    /// Stable key: `builtin:<skill>`, `official:<skill>` or `<source id>:<package id>`.
    pub key: String,
    pub package_id: String,
    /// The skill, for built-in cards (one card per built-in skill).
    pub skill: Option<String>,
    pub name: String,
    /// The one-line "Use when…".
    pub summary: String,
    /// `summary` in the app's other languages, keyed by locale. Only AmericanAI's
    /// own skills (built in or official) have them; the screen falls back to `summary`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub summaries: BTreeMap<String, String>,
    pub description: String,
    pub category: String,
    pub publisher: String,
    pub official: bool,
    /// The publisher or name claims to be AmericanAI but the package is not built in.
    pub impersonation: bool,
    /// Editorial pick. Only built-ins can be featured.
    pub featured: bool,
    pub never: Option<String>,
    pub requires_apps: Vec<String>,
    pub permissions: Option<Permissions>,
    pub network_hosts: Vec<String>,
    pub skills: Vec<String>,
    /// Agent profiles in the package (see [`crate::ListingDetails::agents`]).
    /// The Agents tab lists packages that have any; built-in skills have none.
    #[serde(default)]
    pub agents: Vec<String>,
    pub version: String,
    pub updated: Option<String>,
    pub origin: MarketOrigin,
    pub trust: TrustState,
    pub state: MarketState,
    pub update: Option<MarketUpdate>,
    /// For a version in review that replaces an installed one: what changes.
    pub pending_diff: Option<PackageDiff>,
}

/// The built-in skills as one pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EssentialsPack {
    pub package_id: String,
    pub version: Option<String>,
    pub skills: Vec<String>,
    /// How many of them are switched on for everyone.
    pub added: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marketplace {
    pub essentials: EssentialsPack,
    pub items: Vec<MarketItem>,
    pub sources: Vec<Source>,
}

impl SkillService {
    /// Everything the Skills tab shows. Reads only.
    pub async fn marketplace(&self) -> SkillResult<Marketplace> {
        let mut items = self.builtin_items().await?;
        let essentials = EssentialsPack {
            package_id: BUILTIN_PACKAGE_ID.to_string(),
            version: items.first().map(|i| i.version.clone()),
            skills: items.iter().filter_map(|i| i.skill.clone()).collect(),
            added: items
                .iter()
                .filter(|i| i.state == MarketState::Added)
                .count(),
        };
        items.extend(self.official_items().await?);
        let sources = self.sources().await?;
        let trusted = self.store.publishers().await?;
        for source in sources.iter().filter(|s| s.enabled) {
            for listing in latest_per_package(self.available(Some(source.id)).await?) {
                items.push(self.listing_item(source, listing, &trusted).await?);
            }
        }
        Ok(Marketplace {
            essentials,
            items,
            sources,
        })
    }

    async fn builtin_items(&self) -> SkillResult<Vec<MarketItem>> {
        let Some(pkg) = self.store.package(BUILTIN_PACKAGE_ID).await? else {
            return Ok(Vec::new());
        };
        if !pkg.first_party {
            return Ok(Vec::new());
        }
        let Some(active) = pkg.active_version.clone() else {
            return Ok(Vec::new());
        };
        let version = self.version(BUILTIN_PACKAGE_ID, &active).await?;
        let on: Vec<String> = self
            .assignments(Some(BUILTIN_PACKAGE_ID))
            .await?
            .into_iter()
            .filter(|a| a.scope == Scope::Global && a.enabled)
            .map(|a| a.skill.name)
            .collect();
        let updated = version.approved_at.map(|t| t.to_rfc3339());
        let mut out = Vec::new();
        for info in self.skills_in_version(BUILTIN_PACKAGE_ID, &active).await? {
            let name = info.skill.name.clone();
            out.push(MarketItem {
                key: format!("builtin:{name}"),
                package_id: BUILTIN_PACKAGE_ID.to_string(),
                skill: Some(name.clone()),
                name: display_name(&name, &info.metadata),
                summary: use_when(&info.description),
                summaries: first_party_summaries(&name, &use_when(&info.description)),
                description: info.description.clone(),
                category: category_of(info.metadata.get("category").map(String::as_str))
                    .to_string(),
                publisher: OFFICIAL_PUBLISHER.to_string(),
                official: true,
                impersonation: false,
                featured: BUILTIN_FEATURED.contains(&name.as_str()),
                never: skill_never(&info.metadata),
                requires_apps: skill_required_apps(&info.metadata),
                permissions: Some(version.requested.clone()),
                network_hosts: skill_network_hosts(&info.metadata),
                skills: vec![name.clone()],
                agents: Vec::new(),
                version: active.clone(),
                updated: updated.clone(),
                origin: MarketOrigin::BuiltIn,
                trust: TrustState::Official,
                state: if pkg.enabled && on.contains(&name) {
                    MarketState::Added
                } else {
                    MarketState::Available
                },
                update: None,
                pending_diff: None,
            });
        }
        Ok(out)
    }

    async fn listing_item(
        &self,
        source: &Source,
        listing: AvailablePackage,
        trusted: &[TrustedPublisher],
    ) -> SkillResult<MarketItem> {
        let installed = self.store.package(&listing.package_id).await?;
        // A reserved id never comes from a source; one that offers it is not it.
        let ours = installed.filter(|p| !p.first_party && !p.id.starts_with(FIRST_PARTY_PREFIX));
        let versions: Vec<PackageVersion> = match &ours {
            Some(p) => self.versions(&p.id).await?,
            None => Vec::new(),
        };
        let active = ours
            .as_ref()
            .and_then(|p| p.active_version.as_ref())
            .and_then(|a| versions.iter().find(|v| &v.version == a));
        let pending = versions
            .iter()
            .find(|v| v.state == VersionState::PendingReview);
        let state = match (pending, active) {
            (Some(p), _) => MarketState::InReview {
                version: p.version.clone(),
            },
            (None, Some(_)) if ours.as_ref().is_some_and(|p| p.enabled) => MarketState::Added,
            _ => MarketState::Available,
        };
        let d = &listing.details;
        // What was verified on a fetched copy beats what the listing says.
        let trust = match active.or(pending) {
            Some(v) => trust_of(&v.signature.state, v.signature.public_key.clone(), trusted),
            None => match &d.signature {
                Some(state) => trust_of(state, d.publisher_key.clone(), trusted),
                None => TrustState::NotChecked {
                    publisher_key: d.publisher_key.clone(),
                },
            },
        };
        let update = match active {
            Some(a) => {
                // The installed grant's source: what that version requested.
                update_of(a, &a.requested.network_hosts, &listing)
            }
            None => None,
        };
        Ok(MarketItem {
            key: format!("{}:{}", source.id, listing.package_id),
            package_id: listing.package_id.clone(),
            skill: None,
            name: listing.name.clone(),
            summary: use_when(&listing.description),
            summaries: BTreeMap::new(),
            description: listing.description.clone(),
            category: if d.category.is_empty() {
                OTHER_CATEGORY.to_string()
            } else {
                d.category.clone()
            },
            impersonation: claims_first_party(&listing.publisher)
                || claims_first_party(&listing.name),
            publisher: listing.publisher.clone(),
            official: false,
            featured: false,
            never: d.never.clone(),
            requires_apps: d.requires_apps.clone(),
            permissions: d.permissions.clone(),
            network_hosts: d.network_hosts.clone(),
            skills: d.skills.clone(),
            agents: d.agents.clone(),
            version: listing.version.clone(),
            updated: d.updated.clone(),
            origin: MarketOrigin::Source {
                source_id: source.id,
                name: source.name.clone(),
                location: source.location.clone(),
            },
            trust,
            state,
            update,
            pending_diff: pending.and_then(|p| p.diff.clone()),
        })
    }
}

fn trust_of(
    state: &SignatureState,
    public_key: Option<String>,
    trusted: &[TrustedPublisher],
) -> TrustState {
    match state {
        SignatureState::Unsigned => TrustState::Unsigned,
        SignatureState::Invalid { reason } => TrustState::Invalid {
            reason: reason.clone(),
        },
        SignatureState::Valid => {
            let record = SignatureRecord {
                state: state.clone(),
                algorithm: None,
                public_key: public_key.clone(),
                signature: None,
            };
            match publisher_verification(&record, trusted) {
                PublisherVerification::Verified { publisher, .. } => {
                    TrustState::Trusted { publisher }
                }
                PublisherVerification::Unverified { .. } => TrustState::UnknownKey { public_key },
            }
        }
    }
}

/// The newer version a listing offers over `active`, and what it says it adds.
/// `installed_hosts` are the hosts the installed version requests or its skills name.
fn update_of(
    active: &PackageVersion,
    installed_hosts: &BTreeSet<String>,
    listing: &AvailablePackage,
) -> Option<MarketUpdate> {
    if !crate::prepare::offers_update(&active.version, &listing.version) {
        return None;
    }
    let d = &listing.details;
    let hosts_added: Vec<String> = d
        .network_hosts
        .iter()
        .chain(d.permissions.iter().flat_map(|p| p.network_hosts.iter()))
        .filter(|h| !installed_hosts.contains(*h))
        .cloned()
        .collect::<BTreeSet<String>>()
        .into_iter()
        .collect();
    Some(MarketUpdate {
        version: listing.version.clone(),
        permissions_added: d.permissions.as_ref().map(|p| p.minus(&active.requested)),
        hosts_added,
    })
}

/// One listing per package: the highest version a source offers.
fn latest_per_package(listings: Vec<AvailablePackage>) -> Vec<AvailablePackage> {
    let mut best: BTreeMap<String, AvailablePackage> = BTreeMap::new();
    for l in listings {
        let newer = match best.get(&l.package_id) {
            None => true,
            Some(have) => match (Version::parse(&have.version), Version::parse(&l.version)) {
                (Ok(h), Ok(n)) => n.cmp_precedence(&h).is_gt(),
                _ => false,
            },
        };
        if newer {
            best.insert(l.package_id.clone(), l);
        }
    }
    best.into_values().collect()
}
