//! Sources: the persisted list of places packages come from, and refreshing them.
//!
//! Refreshing a source only *lists* what it offers and notes which installed
//! packages have a newer version there. It installs nothing: taking an offer
//! goes through [`SkillService::stage_available`], and from there through
//! scan and review like any other package.

use super::install::StageOptions;
use super::{SkillService, blocking};
use crate::error::{SkillError, SkillResult};
use crate::fetch::{
    AvailablePackage, Fetched, Fetcher, INDEX_FORMAT, Locator, PackageIndex, RefreshReport, Source,
    SourceKind, UpdateNotice, resolve_index_url,
};
use crate::ingest::{copy_folder, extract_zip};
use crate::limits::Limits;
use crate::manifest::{FIRST_PARTY_PREFIX, PackageManifest, validate_package_id};
use crate::model::{PackageVersion, SourceId};
use crate::paths::link_kind;
use crate::prepare::{looks_like_package, offers_update, prepare};
use crate::signature::SignatureVerifier;
use semver::Version;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod listing;
mod walk;
use walk::*;

/// Most packages listed from one source in one refresh.
const MAX_LISTINGS: usize = 1000;

fn clip(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

impl SkillService {
    /// Remember a place to look for packages. Nothing is fetched until [`refresh`](Self::refresh).
    pub async fn add_source(
        &self,
        name: &str,
        kind: SourceKind,
        location: &str,
    ) -> SkillResult<Source> {
        let name = name.trim();
        let location = location.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(SkillError::Invalid(
                "a source needs a name of 1-100 characters".into(),
            ));
        }
        if location.is_empty() || location.len() > 2000 || location.chars().any(char::is_control) {
            return Err(SkillError::Invalid(
                "a source needs a location (path or URL)".into(),
            ));
        }
        if kind == SourceKind::HttpIndex && !location.starts_with("https://") {
            return Err(SkillError::Invalid(
                "an HTTP index source must be an https:// URL".into(),
            ));
        }
        let source = Source {
            id: SourceId::new(),
            name: name.to_string(),
            kind,
            location: location.to_string(),
            enabled: true,
            last_refreshed_at: None,
            last_error: None,
            created_at: aai_core::now(),
        };
        self.store.insert_source(&source).await?;
        self.record(
            "source_added",
            None,
            None,
            format!("Skill source {name:?} added"),
            json!({ "source_id": source.id, "kind": kind, "location": location }),
        )
        .await?;
        Ok(source)
    }

    pub async fn sources(&self) -> SkillResult<Vec<Source>> {
        Ok(self.store.sources().await?)
    }

    pub async fn source(&self, id: SourceId) -> SkillResult<Source> {
        self.store
            .source(id)
            .await?
            .ok_or_else(|| SkillError::not_found("source", id))
    }

    pub async fn set_source_enabled(&self, id: SourceId, enabled: bool) -> SkillResult<Source> {
        if !self.store.set_source_enabled(id, enabled).await? {
            return Err(SkillError::not_found("source", id));
        }
        self.source(id).await
    }

    /// Forget a source and its listings. Packages installed from it stay installed.
    pub async fn remove_source(&self, id: SourceId) -> SkillResult<()> {
        if !self.store.delete_source(id).await? {
            return Err(SkillError::not_found("source", id));
        }
        self.record(
            "source_removed",
            None,
            None,
            "Skill source removed".to_string(),
            json!({ "source_id": id }),
        )
        .await
    }

    /// What the last refresh of a source (or of all sources) found.
    pub async fn available(&self, source: Option<SourceId>) -> SkillResult<Vec<AvailablePackage>> {
        Ok(self.store.listings(source).await?)
    }

    /// Ask a source what it offers.
    ///
    /// Local folders and archives work with [`LocalFetcher`](crate::LocalFetcher).
    /// Git and HTTP index sources need the application's fetcher; this crate
    /// performs no network access itself. Entries that cannot be read are
    /// reported in `problems` and skipped. A failure of the source as a whole
    /// is stored as its `last_error` and returned.
    pub async fn refresh(
        &self,
        source_id: SourceId,
        fetcher: &dyn Fetcher,
    ) -> SkillResult<RefreshReport> {
        let source = self.source(source_id).await?;
        if !source.enabled {
            return Err(SkillError::Conflict(format!(
                "source {:?} is disabled",
                source.name
            )));
        }
        let scratch = self.new_scratch()?;
        let result = self.refresh_in(&source, fetcher, &scratch).await;
        self.discard_scratch(&scratch);
        match result {
            Ok((mut available, problems)) => {
                available
                    .sort_by(|a, b| (&a.package_id, &a.version).cmp(&(&b.package_id, &b.version)));
                self.store.replace_listings(source_id, &available).await?;
                self.store.set_source_result(source_id, None).await?;
                let mut updates = Vec::new();
                for listing in &available {
                    // A source cannot update what comes from AmericanAI itself.
                    if listing.package_id.starts_with(FIRST_PARTY_PREFIX) {
                        continue;
                    }
                    let Some(pkg) = self.store.package(&listing.package_id).await? else {
                        continue;
                    };
                    let Some(installed) = pkg.active_version else {
                        continue;
                    };
                    if offers_update(&installed, &listing.version) {
                        updates.push(UpdateNotice {
                            package_id: listing.package_id.clone(),
                            installed_version: installed,
                            available_version: listing.version.clone(),
                            source_id,
                        });
                    }
                }
                if !updates.is_empty() {
                    self.record(
                        "updates_available",
                        None,
                        None,
                        format!(
                            "{} update(s) available from {:?}",
                            updates.len(),
                            source.name
                        ),
                        json!({ "source_id": source_id, "updates": updates }),
                    )
                    .await?;
                }
                Ok(RefreshReport {
                    source_id,
                    available,
                    updates,
                    problems,
                })
            }
            Err(e) => {
                self.store
                    .set_source_result(source_id, Some(&e.to_string()))
                    .await?;
                Err(e)
            }
        }
    }

    async fn refresh_in(
        &self,
        source: &Source,
        fetcher: &dyn Fetcher,
        scratch: &Path,
    ) -> SkillResult<(Vec<AvailablePackage>, Vec<String>)> {
        match source.kind {
            SourceKind::HttpIndex => self.refresh_index(source, fetcher).await,
            SourceKind::Archive => {
                let locator = Locator::Archive {
                    path: PathBuf::from(&source.location),
                };
                let fetched = fetcher.fetch(&locator, scratch).await?;
                let listings = self
                    .describe_all(
                        source.id,
                        vec![(fetched, locator, source.location.clone())],
                        scratch,
                    )
                    .await?;
                Ok(listings)
            }
            SourceKind::LocalFolder | SourceKind::Git => {
                let top = match source.kind {
                    SourceKind::Git => Locator::Git {
                        url: source.location.clone(),
                        reference: None,
                        subdir: None,
                    },
                    _ => Locator::Folder {
                        path: PathBuf::from(&source.location),
                    },
                };
                let Fetched::Folder(root) = fetcher.fetch(&top, scratch).await? else {
                    return Err(SkillError::Fetch(
                        "the fetcher returned an archive where a folder was expected".into(),
                    ));
                };
                let walk_root = root.clone();
                let found = blocking(move || candidates(&walk_root)).await?;
                let is_git = source.kind == SourceKind::Git;
                let mut work = Vec::new();
                let mut problems = Vec::new();
                for candidate in found {
                    match candidate {
                        Candidate::Folder { path, relative } => {
                            let label = relative.clone().unwrap_or_else(|| ".".to_string());
                            let locator = if is_git {
                                Locator::Git {
                                    url: source.location.clone(),
                                    reference: None,
                                    subdir: relative,
                                }
                            } else {
                                Locator::Folder { path: path.clone() }
                            };
                            work.push((Fetched::Folder(path), locator, label));
                        }
                        Candidate::Archive { path, relative } => {
                            if is_git {
                                problems.push(format!("{relative}: archives inside a git source are not supported; unpack the package into a folder"));
                            } else {
                                work.push((
                                    Fetched::Archive(path.clone()),
                                    Locator::Archive { path },
                                    relative,
                                ));
                            }
                        }
                    }
                }
                let (listings, mut more) = self.describe_all(source.id, work, scratch).await?;
                problems.append(&mut more);
                Ok((listings, problems))
            }
        }
    }

    /// Fetch a package a source listed and queue it for review.
    ///
    /// The fetched package must declare the same id and version the listing
    /// promised, and (for index sources) the archive must match the listed
    /// checksum. The result is `PendingReview` like any other staged package.
    pub async fn stage_available(
        &self,
        source_id: SourceId,
        package_id: &str,
        version: &str,
        fetcher: &dyn Fetcher,
    ) -> SkillResult<PackageVersion> {
        let source = self.source(source_id).await?;
        let listing = self
            .store
            .listings(Some(source_id))
            .await?
            .into_iter()
            .find(|l| l.package_id == package_id && l.version == version)
            .ok_or_else(|| {
                SkillError::not_found("available package", format!("{package_id} {version}"))
            })?;
        let opts = StageOptions {
            origin: format!("source {:?}: {}", source.name, listing.locator.describe()),
            first_party: false,
            source: Some(source_id),
            expect: Some((listing.package_id.clone(), listing.version.clone())),
            ..StageOptions::default()
        };
        self.stage_located(&listing.locator, fetcher, opts).await
    }
}
