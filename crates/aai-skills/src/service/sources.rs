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
use crate::manifest::{PackageManifest, validate_package_id};
use crate::model::{PackageVersion, SourceId};
use crate::paths::link_kind;
use crate::prepare::{looks_like_package, offers_update, prepare};
use crate::signature::SignatureVerifier;
use semver::Version;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Most packages listed from one source in one refresh.
const MAX_LISTINGS: usize = 1000;

fn clip(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// A candidate found while walking a folder: where it is and how to fetch it again.
enum Candidate {
    Folder {
        path: PathBuf,
        relative: Option<String>,
    },
    Archive {
        path: PathBuf,
        relative: String,
    },
}

/// Find packages in a folder: the folder itself, or its immediate
/// subdirectories and `.zip` files. Links are not followed.
fn candidates(root: &Path) -> SkillResult<Vec<Candidate>> {
    if looks_like_package(root) {
        return Ok(vec![Candidate::Folder {
            path: root.to_path_buf(),
            relative: None,
        }]);
    }
    let mut entries: Vec<std::fs::DirEntry> = std::fs::read_dir(root)
        .map_err(|e| SkillError::io(format!("listing {}", root.display()), e))?
        .collect::<Result<_, _>>()
        .map_err(|e| SkillError::io(format!("listing {}", root.display()), e))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let mut out = Vec::new();
    for entry in entries {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let path = entry.path();
        let Ok(md) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if link_kind(&md).is_some() {
            continue;
        }
        if md.is_dir() && looks_like_package(&path) {
            out.push(Candidate::Folder {
                path,
                relative: Some(name),
            });
        } else if md.is_file() && name.to_ascii_lowercase().ends_with(".zip") {
            out.push(Candidate::Archive {
                path,
                relative: name,
            });
        }
        if out.len() >= MAX_LISTINGS {
            break;
        }
    }
    Ok(out)
}

/// Read a candidate's manifest (or infer one) by running it through the same
/// hardened ingest path as an install, inside a throwaway directory.
fn describe(
    fetched: &Fetched,
    scratch: &Path,
    limits: &Limits,
    verifier: &dyn SignatureVerifier,
) -> SkillResult<(PackageManifest, bool)> {
    let work = scratch.join(uuid::Uuid::now_v7().to_string());
    let content = work.join("content");
    std::fs::create_dir_all(&content)
        .map_err(|e| SkillError::io("creating a staging directory", e))?;
    let result = (|| {
        let (ingest, hint) = match fetched {
            Fetched::Folder(path) => (
                copy_folder(path, &content, limits)?,
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string),
            ),
            Fetched::Archive(path) => (extract_zip(path, &content, limits)?, None),
        };
        let prepared = prepare(
            &work,
            &content,
            hint.as_deref(),
            ingest.findings,
            limits,
            verifier,
        )?;
        Ok((prepared.manifest, prepared.inferred))
    })();
    // Free the space now; the caller removes the whole scratch directory afterwards in any case.
    if let Err(e) = std::fs::remove_dir_all(&work) {
        tracing::debug!(error = %e, "could not remove a listing work directory early");
    }
    result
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

    async fn describe_all(
        &self,
        source_id: SourceId,
        work: Vec<(Fetched, Locator, String)>,
        scratch: &Path,
    ) -> SkillResult<(Vec<AvailablePackage>, Vec<String>)> {
        let limits: Arc<Limits> = self.limits.clone();
        let verifier = self.verifier.clone();
        let scratch = scratch.to_path_buf();
        blocking(move || {
            let mut listings: Vec<AvailablePackage> = Vec::new();
            let mut problems = Vec::new();
            for (fetched, locator, label) in work {
                match describe(&fetched, &scratch, &limits, verifier.as_ref()) {
                    Ok((manifest, inferred)) => {
                        if listings
                            .iter()
                            .any(|l| l.package_id == manifest.id && l.version == manifest.version)
                        {
                            problems.push(format!(
                                "{label}: {} {} is offered more than once; kept the first",
                                manifest.id, manifest.version
                            ));
                            continue;
                        }
                        listings.push(AvailablePackage {
                            source_id,
                            package_id: manifest.id,
                            name: manifest.name,
                            version: manifest.version,
                            publisher: manifest.publisher,
                            description: manifest.description,
                            locator,
                            inferred,
                        });
                    }
                    Err(e) => problems.push(format!("{label}: {e}")),
                }
            }
            Ok((listings, problems))
        })
        .await
    }

    async fn refresh_index(
        &self,
        source: &Source,
        fetcher: &dyn Fetcher,
    ) -> SkillResult<(Vec<AvailablePackage>, Vec<String>)> {
        let max = self.limits.max_index_bytes;
        let bytes = fetcher.fetch_document(&source.location, max).await?;
        if bytes.len() as u64 > max {
            return Err(SkillError::LimitExceeded(format!(
                "the package index is larger than {max} bytes"
            )));
        }
        let index: PackageIndex = serde_json::from_slice(&bytes)
            .map_err(|e| SkillError::Fetch(format!("the package index is not valid: {e}")))?;
        if index.format != INDEX_FORMAT {
            return Err(SkillError::Fetch(format!(
                "package index format {} is not supported; this build understands format {INDEX_FORMAT}",
                index.format
            )));
        }
        let mut listings: Vec<AvailablePackage> = Vec::new();
        let mut problems = Vec::new();
        for (i, entry) in index.packages.into_iter().enumerate() {
            if listings.len() >= MAX_LISTINGS {
                problems.push(format!(
                    "the index lists more than {MAX_LISTINGS} packages; the rest were ignored"
                ));
                break;
            }
            let label = format!("entry {} ({})", i + 1, clip(&entry.id, 60));
            if let Err(problem) = validate_package_id(&entry.id) {
                problems.push(format!("{label}: id {problem}"));
                continue;
            }
            if Version::parse(&entry.version).is_err() {
                problems.push(format!(
                    "{label}: version {:?} is not a semantic version",
                    clip(&entry.version, 40)
                ));
                continue;
            }
            if entry.sha256.len() != 64 || !entry.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                problems.push(format!("{label}: sha256 must be 64 hex characters"));
                continue;
            }
            let url = match resolve_index_url(&source.location, &entry.url) {
                Ok(url) => url,
                Err(problem) => {
                    problems.push(format!("{label}: {problem}"));
                    continue;
                }
            };
            if listings
                .iter()
                .any(|l| l.package_id == entry.id && l.version == entry.version)
            {
                problems.push(format!("{label}: listed more than once; kept the first"));
                continue;
            }
            listings.push(AvailablePackage {
                source_id: source.id,
                package_id: entry.id,
                name: clip(&entry.name, 100),
                version: entry.version,
                publisher: clip(&entry.publisher, 100),
                description: clip(&entry.description, 2000),
                locator: Locator::Http {
                    url,
                    sha256: Some(entry.sha256.to_lowercase()),
                },
                inferred: false,
            });
        }
        Ok((listings, problems))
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
            archive_sha256: None,
        };
        self.stage_located(&listing.locator, fetcher, opts).await
    }
}
