//! The install pipeline: fetch → scan → pending review → approved | rejected,
//! plus integrity verification, quarantine, rollback and uninstall.
//!
//! Invariants this module maintains:
//! - A version reaches `Approved` only through [`SkillService::approve`] (or
//!   the first-party path in `builtin`), which records the granted
//!   permissions and the approved content hash.
//! - Granted permissions are always a subset of the requested ones.
//! - The files of an approved version are compared with the approved hash
//!   before anything is served from them; a mismatch quarantines the version.
//! - A new version never replaces the installed one until it is approved.

use super::{SkillService, blocking};
use crate::error::{SkillError, SkillResult};
use crate::fetch::{Fetched, Fetcher, Locator};
use crate::ingest::{Ingest, copy_folder, extract_zip};
use crate::inventory::{content_hash, inventory, sha256_hex};
use crate::manifest::{ContentKind, FIRST_PARTY_PREFIX, Permissions};
use crate::model::{Approval, Package, PackageVersion, Review, SkillInfo, SourceId, VersionState};
use crate::paths::{read_within, resolve_within};
use crate::prepare::{Prepared, compute_diff, describe_drift, parse_declared, prepare};
use crate::scan::{ScanInput, ScanReport, ScannedSkill, scan_package};
use crate::signature::{PublisherVerification, TrustedPublisher, publisher_verification};
use crate::store::{PackageRow, VersionRow};
use serde_json::json;
use std::path::{Path, PathBuf};

mod decide;
mod integrity;
mod restore;
mod stage;

pub use restore::{KEPT_VERSIONS, RestoreRequest};

/// How a staging request is treated.
#[derive(Debug, Clone, Default)]
pub(crate) struct StageOptions {
    /// Shown to the reviewer as the place the files came from.
    pub origin: String,
    /// Only the built-in installer sets this.
    pub first_party: bool,
    pub source: Option<SourceId>,
    /// `(package id, version)` a source listing promised; staging fails if the package says otherwise.
    pub expect: Option<(String, String)>,
    /// SHA-256 an index promised for the archive file.
    pub archive_sha256: Option<String>,
    /// An official marketplace skill. Only `service/official.rs` sets this.
    pub official: Option<super::official::OfficialPackage>,
}

fn remove_dir_if_present(dir: &Path) -> SkillResult<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(SkillError::io(format!("removing {}", dir.display()), e)),
    }
}

impl SkillService {
    /// Scan the stored files of a fetched version and move it to `PendingReview`.
    async fn scan_and_queue(
        &self,
        id: &str,
        version: &str,
        prepared: Prepared,
    ) -> SkillResult<PackageVersion> {
        let row =
            self.store.version(id, version).await?.ok_or_else(|| {
                SkillError::not_found("package version", format!("{id} {version}"))
            })?;
        let root = self.abs(&row.install_dir);
        let report = blocking(move || {
            let skills: Vec<ScannedSkill<'_>> = prepared
                .skills
                .iter()
                .map(|(dir, parsed)| ScannedSkill {
                    rel_dir: dir,
                    parsed,
                })
                .collect();
            Ok(scan_package(ScanInput {
                root: &root,
                manifest: &prepared.manifest,
                inferred: prepared.inferred,
                files: &prepared.files,
                skills: &skills,
                signature: &prepared.signature,
                ingest: prepared.findings,
            }))
        })
        .await?;
        self.store.set_scan(id, version, &report).await?;

        let package = self
            .store
            .package(id)
            .await?
            .ok_or_else(|| SkillError::not_found("package", id))?;
        let diff = match package.active_version.as_deref() {
            Some(active) if active != version => match self.store.version(id, active).await? {
                Some(old) => {
                    let old_skills = self.store.skills_of_version(id, active).await?;
                    let new_skills = self.store.skills_of_version(id, version).await?;
                    Some(compute_diff(
                        &old.version,
                        &old_skills,
                        &row.version,
                        &new_skills,
                    ))
                }
                None => None,
            },
            _ => None,
        };
        self.store.set_pending(id, version, diff.as_ref()).await?;
        let serious = report.serious().count();
        self.record(
            "package_pending_review",
            Some(id),
            Some(version),
            match &diff {
                Some(d) => format!("Update for {id} awaits review ({})", d.summary),
                None => format!(
                    "{id} {version} awaits review ({} finding(s), {serious} serious)",
                    report.findings.len()
                ),
            },
            json!({
                "findings": report.findings.len(),
                "serious_findings": serious,
                "is_update": diff.is_some(),
                "widens_permissions": diff.as_ref().is_some_and(|d| d.widens_permissions()),
            }),
        )
        .await?;
        self.version(id, version).await
    }

    /// Re-run the static scan on a version that has not been decided yet (for
    /// example after a crash between fetch and scan). The stored files must
    /// still match the hash recorded at fetch time.
    pub async fn rescan(&self, package_id: &str, version: &str) -> SkillResult<PackageVersion> {
        let row = self.version_row(package_id, version).await?;
        if !row.version.state.is_undecided() {
            return Err(SkillError::Conflict(format!(
                "{package_id} {version} is {}; only undecided versions can be rescanned",
                row.version.state.as_str()
            )));
        }
        let root = self.abs(&row.install_dir);
        let limits = self.limits.clone();
        let v = row.version.clone();
        let prepared = blocking(move || {
            let files = inventory(&root, &limits)?;
            if content_hash(&files) != v.content_hash {
                return Err(SkillError::Conflict(format!(
                    "the staged files changed since they were fetched ({}); fetch the package again",
                    describe_drift(&v.files, &files)
                )));
            }
            let skills = parse_declared(&root, &v.manifest, &files, &limits)?;
            Ok(Prepared {
                root,
                manifest: v.manifest,
                inferred: v.inferred,
                files,
                content_hash: v.content_hash,
                skills,
                signature: v.signature,
                findings: Vec::new(),
            })
        })
        .await?;
        self.scan_and_queue(package_id, version, prepared).await
    }

    // ---- reading state --------------------------------------------------

    pub(crate) async fn package_row(&self, id: &str) -> SkillResult<PackageRow> {
        self.store
            .package(id)
            .await?
            .ok_or_else(|| SkillError::not_found("package", id))
    }

    pub(crate) async fn version_row(&self, id: &str, version: &str) -> SkillResult<VersionRow> {
        self.store
            .version(id, version)
            .await?
            .ok_or_else(|| SkillError::not_found("package version", format!("{id} {version}")))
    }

    /// Every known package with its derived status. Includes packages that are pending or rejected.
    pub async fn list_packages(&self) -> SkillResult<Vec<Package>> {
        let mut out = Vec::new();
        for row in self.store.packages().await? {
            out.push(self.package_view(row).await?);
        }
        Ok(out)
    }

    pub async fn package(&self, id: &str) -> SkillResult<Package> {
        let row = self.package_row(id).await?;
        self.package_view(row).await
    }

    /// One fetched version with its scan, diff and permissions.
    pub async fn version(&self, package_id: &str, version: &str) -> SkillResult<PackageVersion> {
        Ok(self.version_row(package_id, version).await?.version)
    }

    /// All fetched versions of a package, newest first.
    pub async fn versions(&self, package_id: &str) -> SkillResult<Vec<PackageVersion>> {
        self.package_row(package_id).await?;
        Ok(self
            .store
            .versions(package_id)
            .await?
            .into_iter()
            .map(|r| r.version)
            .collect())
    }

    /// Versions waiting for the user's decision, across all packages.
    pub async fn pending_reviews(&self) -> SkillResult<Vec<PackageVersion>> {
        let mut out = Vec::new();
        for pkg in self.store.packages().await? {
            for row in self.store.versions(&pkg.id).await? {
                if row.version.state == VersionState::PendingReview {
                    out.push(row.version);
                }
            }
        }
        Ok(out)
    }

    /// Everything a review screen needs for one version.
    pub async fn review(&self, package_id: &str, version: &str) -> SkillResult<Review> {
        let package = self.package(package_id).await?;
        let version = self.version(package_id, version).await?;
        let skills = self
            .store
            .skills_of_version(package_id, &version.version)
            .await?;
        let trusted = self.store.publishers().await?;
        let publisher = publisher_verification(&version.signature, &trusted);
        let serious_findings = version.scan.serious().count();
        Ok(Review {
            package,
            version,
            skills,
            publisher,
            serious_findings,
        })
    }

    /// Skills contained in a specific version, whatever its state. For review
    /// screens; agents only ever get skills through the catalogue.
    pub async fn skills_in_version(
        &self,
        package_id: &str,
        version: &str,
    ) -> SkillResult<Vec<SkillInfo>> {
        self.version_row(package_id, version).await?;
        Ok(self.store.skills_of_version(package_id, version).await?)
    }

    // ---- trusted publishers --------------------------------------------

    /// Trust a publisher's Ed25519 public key (hex). From now on, packages
    /// with a valid signature from this key are reported as verified, under
    /// the `name` given here rather than the name the package claims.
    pub async fn trust_publisher(
        &self,
        name: &str,
        public_key_hex: &str,
    ) -> SkillResult<TrustedPublisher> {
        let key = crate::inventory::unhex(public_key_hex.trim()).filter(|k| k.len() == 32);
        let Some(key) = key else {
            return Err(SkillError::Invalid(
                "a publisher key must be 64 hex characters (a 32-byte Ed25519 public key)".into(),
            ));
        };
        if name.trim().is_empty() {
            return Err(SkillError::Invalid(
                "a trusted publisher needs a name".into(),
            ));
        }
        let hex = crate::inventory::hex(&key);
        self.store.upsert_publisher(&hex, name.trim()).await?;
        self.record(
            "publisher_trusted",
            None,
            None,
            format!("Publisher key trusted as {:?}", name.trim()),
            json!({ "public_key": hex, "name": name.trim() }),
        )
        .await?;
        let all = self.store.publishers().await?;
        all.into_iter()
            .find(|p| p.public_key == hex)
            .ok_or_else(|| SkillError::not_found("trusted publisher", hex))
    }

    /// Stop trusting a key. Packages signed with it go back to unverified; nothing is uninstalled.
    pub async fn revoke_publisher(&self, public_key_hex: &str) -> SkillResult<bool> {
        let hex = public_key_hex.trim().to_lowercase();
        let removed = self.store.delete_publisher(&hex).await?;
        if removed {
            self.record(
                "publisher_revoked",
                None,
                None,
                "Publisher key no longer trusted".to_string(),
                json!({ "public_key": hex }),
            )
            .await?;
        }
        Ok(removed)
    }

    pub async fn trusted_publishers(&self) -> SkillResult<Vec<TrustedPublisher>> {
        Ok(self.store.publishers().await?)
    }

    /// Whether the publisher of a version is verified right now.
    pub async fn publisher_status(
        &self,
        package_id: &str,
        version: &str,
    ) -> SkillResult<PublisherVerification> {
        let v = self.version(package_id, version).await?;
        Ok(publisher_verification(
            &v.signature,
            &self.store.publishers().await?,
        ))
    }

    /// What the user granted the installed version of a package.
    pub async fn granted_permissions(&self, package_id: &str) -> SkillResult<Permissions> {
        let package = self.package_row(package_id).await?;
        let Some(active) = package.active_version else {
            return Ok(Permissions::none());
        };
        let row = self.version_row(package_id, &active).await?;
        Ok(match row.version.state {
            VersionState::Approved => row.version.granted.unwrap_or_default(),
            _ => Permissions::none(),
        })
    }
}

fn read_archive_for_hash(path: &PathBuf, max: u64) -> SkillResult<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)
        .map_err(|e| SkillError::io(format!("opening archive {}", path.display()), e))?;
    let mut buf = Vec::new();
    file.take(max.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| SkillError::io("reading the archive", e))?;
    if buf.len() as u64 > max {
        return Err(SkillError::LimitExceeded(format!(
            "the archive is larger than {max} bytes"
        )));
    }
    Ok(buf)
}
