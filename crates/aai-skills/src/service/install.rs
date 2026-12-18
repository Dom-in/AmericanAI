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
}

fn remove_dir_if_present(dir: &Path) -> SkillResult<()> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(SkillError::io(format!("removing {}", dir.display()), e)),
    }
}

impl SkillService {
    // ---- staging --------------------------------------------------------

    /// Fetch a package or bare skill from a local folder and queue it for review.
    ///
    /// The folder is copied (links are not followed), scanned, and left in
    /// `PendingReview`. Nothing in it is visible to any agent until
    /// [`approve`](Self::approve).
    pub async fn stage_folder(&self, path: &Path) -> SkillResult<PackageVersion> {
        let opts = StageOptions {
            origin: format!("folder {}", path.display()),
            ..StageOptions::default()
        };
        self.stage_fetched(Fetched::Folder(path.to_path_buf()), opts)
            .await
    }

    /// Fetch a package or bare skill from a local `.zip` file and queue it for review.
    pub async fn stage_archive(&self, path: &Path) -> SkillResult<PackageVersion> {
        let opts = StageOptions {
            origin: format!("archive {}", path.display()),
            ..StageOptions::default()
        };
        self.stage_fetched(Fetched::Archive(path.to_path_buf()), opts)
            .await
    }

    /// Fetch a package through `fetcher` and queue it for review.
    pub async fn stage(
        &self,
        locator: &Locator,
        fetcher: &dyn Fetcher,
    ) -> SkillResult<PackageVersion> {
        self.stage_located(
            locator,
            fetcher,
            StageOptions {
                origin: locator.describe(),
                ..StageOptions::default()
            },
        )
        .await
    }

    pub(crate) async fn stage_located(
        &self,
        locator: &Locator,
        fetcher: &dyn Fetcher,
        mut opts: StageOptions,
    ) -> SkillResult<PackageVersion> {
        let scratch = self.new_scratch()?;
        let result = async {
            let fetched = fetcher.fetch(locator, &scratch).await?;
            let fetched = match (locator, fetched) {
                (
                    Locator::Git {
                        subdir: Some(sub), ..
                    },
                    Fetched::Folder(root),
                ) => Fetched::Folder(resolve_within(&root, sub)?),
                (_, other) => other,
            };
            if let Locator::Http {
                sha256: Some(expected),
                ..
            } = locator
            {
                opts.archive_sha256 = Some(expected.clone());
            }
            self.stage_fetched(fetched, opts).await
        }
        .await;
        self.discard_scratch(&scratch);
        result
    }

    /// Ingest, describe, store, scan and queue. The heart of the pipeline.
    pub(crate) async fn stage_fetched(
        &self,
        fetched: Fetched,
        opts: StageOptions,
    ) -> SkillResult<PackageVersion> {
        let scratch = self.new_scratch()?;
        let result = self.stage_in(&scratch, fetched, &opts).await;
        self.discard_scratch(&scratch);
        if let Err(e) = &result
            && matches!(
                e,
                SkillError::LimitExceeded(_) | SkillError::Archive(_) | SkillError::TooLarge { .. }
            )
        {
            self.record(
                "package_refused",
                None,
                None,
                format!("Package from {} was refused: {e}", opts.origin),
                json!({ "origin": opts.origin, "reason": e.to_string() }),
            )
            .await?;
        }
        result
    }

    async fn stage_in(
        &self,
        scratch: &Path,
        fetched: Fetched,
        opts: &StageOptions,
    ) -> SkillResult<PackageVersion> {
        let prepared = self
            .ingest_and_prepare(scratch, fetched, opts.archive_sha256.clone())
            .await?;
        let id = prepared.manifest.id.clone();
        let version = prepared.manifest.version.clone();

        if !opts.first_party && id.starts_with(FIRST_PARTY_PREFIX) {
            return Err(SkillError::InvalidManifest(format!(
                "package ids starting with {FIRST_PARTY_PREFIX:?} are reserved for content built into AmericanAI"
            )));
        }
        if let Some((want_id, want_version)) = &opts.expect
            && (*want_id != id || *want_version != version)
        {
            return Err(SkillError::Conflict(format!(
                "the source listed {want_id} {want_version} but the fetched package declares {id} {version}"
            )));
        }

        let existing = self.store.package(&id).await?;
        if let Some(pkg) = &existing
            && pkg.first_party != opts.first_party
        {
            return Err(SkillError::Conflict(format!(
                "package id {id} is already used by a {} package",
                if pkg.first_party {
                    "built-in"
                } else {
                    "third-party"
                }
            )));
        }
        let mut replaced = false;
        for row in self.store.versions(&id).await? {
            let other = &row.version;
            if other.version != version {
                if other.version.eq_ignore_ascii_case(&version) {
                    return Err(SkillError::Conflict(format!(
                        "version {version} differs from the already fetched {} only by letter case",
                        other.version
                    )));
                }
                continue;
            }
            match other.state {
                VersionState::Approved | VersionState::Superseded => {
                    return Err(SkillError::Conflict(
                        if other.content_hash == prepared.content_hash {
                            format!("{id} {version} is already installed with identical content")
                        } else {
                            format!(
                                "{id} {version} is already approved with different content; changed content must carry a new version number"
                            )
                        },
                    ));
                }
                // An undecided, rejected or quarantined copy is replaced by the fresh fetch.
                VersionState::Quarantined
                | VersionState::Fetched
                | VersionState::Scanned
                | VersionState::PendingReview
                | VersionState::Rejected => replaced = true,
            }
            self.store.delete_version(&id, &version).await?;
            let old_dir = self.abs(&row.install_dir);
            blocking(move || remove_dir_if_present(&old_dir)).await?;
        }
        // A quarantined version may still be what the package points at; it is gone now.
        if replaced
            && let Some(pkg) = &existing
            && (pkg.active_version.as_deref() == Some(&version)
                || pkg.previous_version.as_deref() == Some(&version))
        {
            let keep = |v: &Option<String>| v.clone().filter(|v| *v != version);
            self.store
                .set_package_versions(
                    &id,
                    keep(&pkg.active_version).as_deref(),
                    keep(&pkg.previous_version).as_deref(),
                )
                .await?;
        }

        // Move the files into their permanent, per-version directory.
        let install_dir = format!("packages/{id}/{version}");
        let target = self.abs(&install_dir);
        let from = prepared.root.clone();
        blocking(move || {
            remove_dir_if_present(&target)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| SkillError::io("creating the package directory", e))?;
            }
            std::fs::rename(&from, &target)
                .map_err(|e| SkillError::io("moving the package into place", e))
        })
        .await?;

        let now = aai_core::now();
        let created = self
            .store
            .ensure_package(
                &id,
                &prepared.manifest.name,
                &prepared.manifest.publisher,
                opts.first_party,
                opts.source,
            )
            .await?;
        if !created && let Some(source) = opts.source {
            self.store.set_package_source(&id, source).await?;
        }
        let record = PackageVersion {
            package_id: id.clone(),
            version: version.clone(),
            state: VersionState::Fetched,
            manifest: prepared.manifest.clone(),
            inferred: prepared.inferred,
            origin: opts.origin.clone(),
            content_hash: prepared.content_hash.clone(),
            files: prepared.files.clone(),
            requested: prepared.manifest.permissions.clone(),
            granted: None,
            approved_hash: None,
            approved_by: None,
            approved_at: None,
            scan: ScanReport::empty(),
            diff: None,
            signature: prepared.signature.clone(),
            state_reason: None,
            created_at: now,
            updated_at: now,
        };
        self.store.insert_version(&record, &install_dir).await?;
        let infos = prepared.skill_infos();
        for info in &infos {
            self.store.insert_skill(info).await?;
        }
        self.record(
            "package_fetched",
            Some(&id),
            Some(&version),
            format!("Fetched {} {version} from {}", prepared.manifest.name, opts.origin),
            json!({ "origin": opts.origin, "content_hash": prepared.content_hash, "files": prepared.files.len(), "inferred": prepared.inferred }),
        )
        .await?;

        self.scan_and_queue(&id, &version, prepared).await
    }

    async fn ingest_and_prepare(
        &self,
        scratch: &Path,
        fetched: Fetched,
        archive_sha256: Option<String>,
    ) -> SkillResult<Prepared> {
        let limits = self.limits.clone();
        let verifier = self.verifier.clone();
        let scratch = scratch.to_path_buf();
        blocking(move || {
            let content = scratch.join("content");
            std::fs::create_dir_all(&content).map_err(|e| SkillError::io("creating a staging directory", e))?;
            let (ingest, hint): (Ingest, Option<String>) = match &fetched {
                Fetched::Folder(path) => (copy_folder(path, &content, &limits)?, path.file_name().and_then(|n| n.to_str()).map(str::to_string)),
                Fetched::Archive(path) => {
                    if let Some(expected) = &archive_sha256 {
                        let bytes = read_archive_for_hash(path, limits.max_archive_bytes)?;
                        let actual = sha256_hex(&bytes);
                        if !actual.eq_ignore_ascii_case(expected) {
                            return Err(SkillError::Fetch(format!(
                                "the downloaded archive does not match the checksum its index listed (expected {expected}, got {actual})"
                            )));
                        }
                    }
                    (extract_zip(path, &content, &limits)?, None)
                }
            };
            prepare(&scratch, &content, hint.as_deref(), ingest.findings, &limits, verifier.as_ref())
        })
        .await
    }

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

    // ---- decisions ------------------------------------------------------

    /// Approve a pending version and make it the installed one.
    ///
    /// Fails with [`SkillError::PermissionNotRequested`] if the grant contains
    /// anything the package did not ask for, with
    /// [`SkillError::ReviewRequired`] if the scan has serious findings that
    /// were not acknowledged, and with [`SkillError::Conflict`] if the content
    /// hash is not the one staged. The staged files are re-hashed first: if
    /// they changed since the scan the version is quarantined instead.
    ///
    /// The previously installed version (if any) becomes the rollback target.
    pub async fn approve(
        &self,
        package_id: &str,
        version: &str,
        approval: Approval,
    ) -> SkillResult<PackageVersion> {
        self.approve_inner(package_id, version, approval).await
    }

    pub(crate) async fn approve_inner(
        &self,
        package_id: &str,
        version: &str,
        approval: Approval,
    ) -> SkillResult<PackageVersion> {
        let row = self.version_row(package_id, version).await?;
        let v = &row.version;
        if v.state != VersionState::PendingReview {
            return Err(SkillError::Conflict(format!(
                "{package_id} {version} is {}, not pending review",
                v.state.as_str()
            )));
        }
        if approval.approved_by.trim().is_empty() {
            return Err(SkillError::Invalid(
                "an approval must say who approved".into(),
            ));
        }
        if approval.content_hash != v.content_hash {
            return Err(SkillError::Conflict(format!(
                "the content under review changed: approval names hash {} but the staged content is {}",
                approval.content_hash, v.content_hash
            )));
        }
        let excess = approval.granted.minus(&v.requested);
        if !excess.is_empty() {
            return Err(SkillError::PermissionNotRequested(excess.describe()));
        }
        let serious = v.scan.serious().count();
        if serious > 0 && !approval.acknowledge_findings {
            return Err(SkillError::ReviewRequired(format!(
                "the scan reported {serious} finding(s) of high or critical severity; they must be acknowledged explicitly"
            )));
        }
        if let Err(reason) = self.check_integrity(&row, &v.content_hash).await? {
            self.quarantine(package_id, version, &reason).await?;
            return Err(SkillError::Quarantined {
                package: package_id.into(),
                version: version.into(),
                reason,
            });
        }

        let package = self.package_row(package_id).await?;
        let old_active = package.active_version.clone().filter(|a| a != version);
        let old_state = match &old_active {
            Some(a) => self
                .store
                .version(package_id, a)
                .await?
                .map(|r| r.version.state),
            None => None,
        };
        // Only an intact approved version is worth rolling back to.
        let previous = if old_state == Some(VersionState::Approved) {
            old_active.clone()
        } else {
            package.previous_version.clone().filter(|p| p != version)
        };
        let at = aai_core::now();
        let applied = self
            .store
            .approve_and_activate(
                package_id,
                version,
                &v.content_hash,
                &approval.granted,
                approval.approved_by.trim(),
                at,
                old_active.as_deref(),
                previous.as_deref(),
                (&v.manifest.name, &v.manifest.publisher),
            )
            .await?;
        if !applied {
            return Err(SkillError::Conflict(format!(
                "{package_id} {version} changed while it was being approved; review it again"
            )));
        }

        // Keep the installed version and one rollback target; drop older superseded versions.
        for other in self.store.versions(package_id).await? {
            let keep = other.version.version == version
                || Some(&other.version.version) == previous.as_ref();
            if !keep && other.version.state == VersionState::Superseded {
                self.remove_version_files_and_row(&other).await?;
            }
        }

        let withheld = v.requested.minus(&approval.granted);
        self.record(
            "package_approved",
            Some(package_id),
            Some(version),
            format!(
                "{} {version} approved by {} (granted: {})",
                v.manifest.name,
                approval.approved_by.trim(),
                approval.granted.describe()
            ),
            json!({
                "approved_by": approval.approved_by.trim(),
                "approved_hash": v.content_hash,
                "granted": approval.granted,
                "requested_but_withheld": withheld,
                "replaced_version": old_active,
                "acknowledged_serious_findings": serious,
            }),
        )
        .await?;
        self.version(package_id, version).await
    }

    pub(crate) async fn remove_version_files_and_row(&self, row: &VersionRow) -> SkillResult<()> {
        self.store
            .delete_version(&row.version.package_id, &row.version.version)
            .await?;
        let dir = self.abs(&row.install_dir);
        blocking(move || remove_dir_if_present(&dir)).await
    }

    /// Decline a version that has not been decided. Its files are deleted; the
    /// record (with scan and reason) is kept. The installed version, if any, is untouched.
    pub async fn reject(
        &self,
        package_id: &str,
        version: &str,
        reason: &str,
    ) -> SkillResult<PackageVersion> {
        let row = self.version_row(package_id, version).await?;
        if !row.version.state.is_undecided() {
            return Err(SkillError::Conflict(format!(
                "{package_id} {version} is {}; only undecided versions can be rejected",
                row.version.state.as_str()
            )));
        }
        self.store
            .set_state(package_id, version, VersionState::Rejected, Some(reason))
            .await?;
        let dir = self.abs(&row.install_dir);
        blocking(move || remove_dir_if_present(&dir)).await?;
        self.record(
            "package_rejected",
            Some(package_id),
            Some(version),
            format!("{package_id} {version} rejected: {reason}"),
            json!({ "reason": reason }),
        )
        .await?;
        self.version(package_id, version).await
    }

    /// Switch a whole package off or on. A disabled package keeps its files,
    /// approval and assignments, but agents see nothing from it.
    pub async fn set_package_enabled(
        &self,
        package_id: &str,
        enabled: bool,
    ) -> SkillResult<Package> {
        let row = self.package_row(package_id).await?;
        if row.enabled != enabled {
            self.store.set_package_enabled(package_id, enabled).await?;
            self.record(
                if enabled {
                    "package_enabled"
                } else {
                    "package_disabled"
                },
                Some(package_id),
                row.active_version.as_deref(),
                format!(
                    "{} {}",
                    row.name,
                    if enabled { "enabled" } else { "disabled" }
                ),
                json!({}),
            )
            .await?;
        }
        self.package(package_id).await
    }

    /// Return to the previously approved version.
    ///
    /// The target's files are verified against the hash approved for it; the
    /// permissions granted to that version apply again. The version rolled
    /// back from becomes the new rollback target (unless it was quarantined).
    pub async fn rollback(&self, package_id: &str) -> SkillResult<Package> {
        let package = self.package_row(package_id).await?;
        let Some(target) = package.previous_version.clone() else {
            return Err(SkillError::Conflict(format!(
                "{package_id} has no earlier approved version to roll back to"
            )));
        };
        let row = self.version_row(package_id, &target).await?;
        if row.version.state != VersionState::Superseded {
            return Err(SkillError::Conflict(format!(
                "{package_id} {target} is {}; it cannot be restored",
                row.version.state.as_str()
            )));
        }
        let approved_hash = row.version.approved_hash.clone().unwrap_or_default();
        if let Err(reason) = self.check_integrity(&row, &approved_hash).await? {
            self.quarantine(package_id, &target, &reason).await?;
            return Err(SkillError::Quarantined {
                package: package_id.into(),
                version: target,
                reason,
            });
        }
        let current = package.active_version.clone();
        let current_state = match &current {
            Some(c) => self
                .store
                .version(package_id, c)
                .await?
                .map(|r| r.version.state),
            None => None,
        };
        let new_previous = if current_state == Some(VersionState::Approved) {
            current.clone()
        } else {
            None
        };
        let restored = self
            .store
            .restore_version(
                package_id,
                &target,
                current.as_deref(),
                new_previous.as_deref(),
                (&row.version.manifest.name, &row.version.manifest.publisher),
            )
            .await?;
        if !restored {
            return Err(SkillError::Conflict(format!(
                "{package_id} {target} changed while rolling back; try again"
            )));
        }
        self.record(
            "package_rolled_back",
            Some(package_id),
            Some(&target),
            format!(
                "{package_id} rolled back to {target}{}",
                current
                    .as_ref()
                    .map(|c| format!(" from {c}"))
                    .unwrap_or_default()
            ),
            json!({ "from_version": current, "to_version": target }),
        )
        .await?;
        self.package(package_id).await
    }

    /// Remove a package completely: every version's files, its skills,
    /// assignments and usage counters. Built-in packages can be disabled but
    /// not uninstalled.
    ///
    /// Database rows go first, files second: if deleting files fails the
    /// error is returned and the leftover directory is no longer referenced
    /// by anything an agent can reach.
    pub async fn uninstall(&self, package_id: &str) -> SkillResult<()> {
        let package = self.package_row(package_id).await?;
        if package.first_party {
            return Err(SkillError::Conflict(format!(
                "{package_id} is built in; disable it instead of uninstalling"
            )));
        }
        self.store.delete_package(package_id).await?;
        let dir = self.abs(&format!("packages/{package_id}"));
        let removal = blocking(move || remove_dir_if_present(&dir)).await;
        self.record(
            "package_uninstalled",
            Some(package_id),
            package.active_version.as_deref(),
            format!("{} uninstalled", package.name),
            json!({ "files_removed": removal.is_ok() }),
        )
        .await?;
        removal
    }

    // ---- integrity ------------------------------------------------------

    /// Compare a version's files on disk with `expected_hash`.
    /// `Ok(Err(reason))` means they differ (or cannot be read as a clean tree).
    pub(crate) async fn check_integrity(
        &self,
        row: &VersionRow,
        expected_hash: &str,
    ) -> SkillResult<Result<(), String>> {
        let root = self.abs(&row.install_dir);
        let limits = self.limits.clone();
        let approved_files = row.version.files.clone();
        let expected = expected_hash.to_string();
        blocking(move || {
            Ok(match inventory(&root, &limits) {
                Ok(files) if content_hash(&files) == expected => Ok(()),
                Ok(files) => Err(format!(
                    "installed files no longer match the approved content ({})",
                    describe_drift(&approved_files, &files)
                )),
                Err(e) => Err(format!("installed files could not be verified: {e}")),
            })
        })
        .await
    }

    /// Mark a version quarantined and tell the world.
    pub(crate) async fn quarantine(
        &self,
        package_id: &str,
        version: &str,
        reason: &str,
    ) -> SkillResult<()> {
        self.store
            .set_state(package_id, version, VersionState::Quarantined, Some(reason))
            .await?;
        tracing::warn!(
            package = package_id,
            version,
            reason,
            "skill package quarantined"
        );
        self.record(
            "package_quarantined",
            Some(package_id),
            Some(version),
            format!("{package_id} {version} quarantined: {reason}"),
            json!({ "reason": reason }),
        )
        .await
    }

    /// The installed version of a package, proven intact.
    ///
    /// Every path that serves package content to an agent goes through here:
    /// the package must be enabled, its active version approved, and its
    /// files must hash to exactly what the user approved. A mismatch
    /// quarantines the version, records an audit entry and event, and fails.
    pub(crate) async fn verified_active(
        &self,
        package_id: &str,
    ) -> SkillResult<(PackageRow, VersionRow)> {
        let package = self.package_row(package_id).await?;
        let Some(active) = package.active_version.clone() else {
            return Err(SkillError::NotAvailable(format!(
                "{package_id} has not been approved"
            )));
        };
        let row = self.version_row(package_id, &active).await?;
        match row.version.state {
            VersionState::Approved => {}
            VersionState::Quarantined => {
                return Err(SkillError::Quarantined {
                    package: package_id.into(),
                    version: active,
                    reason: row
                        .version
                        .state_reason
                        .clone()
                        .unwrap_or_else(|| "integrity check failed".into()),
                });
            }
            other => {
                return Err(SkillError::NotAvailable(format!(
                    "{package_id} {active} is {}",
                    other.as_str()
                )));
            }
        }
        if !package.enabled {
            return Err(SkillError::NotAvailable(format!(
                "{package_id} is disabled"
            )));
        }
        let Some(approved_hash) = row.version.approved_hash.clone() else {
            return Err(SkillError::NotAvailable(format!(
                "{package_id} {active} has no recorded approval"
            )));
        };
        if let Err(reason) = self.check_integrity(&row, &approved_hash).await? {
            self.quarantine(package_id, &active, &reason).await?;
            return Err(SkillError::Quarantined {
                package: package_id.into(),
                version: active,
                reason,
            });
        }
        Ok((package, row))
    }

    /// Check the installed version of a package against its approved hash
    /// now. Returns `Ok(())` when intact; quarantines and returns
    /// [`SkillError::Quarantined`] when not.
    pub async fn verify_package(&self, package_id: &str) -> SkillResult<()> {
        self.verified_active(package_id).await.map(|_| ())
    }

    /// Run [`verify_package`](Self::verify_package) over every installed,
    /// enabled package. Returns the ids that were (or already are) quarantined.
    pub async fn verify_all(&self) -> SkillResult<Vec<String>> {
        let mut quarantined = Vec::new();
        for pkg in self.store.packages().await? {
            if pkg.active_version.is_none() || !pkg.enabled {
                continue;
            }
            match self.verified_active(&pkg.id).await {
                Ok(_) | Err(SkillError::NotAvailable(_)) => {}
                Err(SkillError::Quarantined { .. }) => quarantined.push(pkg.id),
                Err(e) => return Err(e),
            }
        }
        Ok(quarantined)
    }

    // ---- non-skill contents --------------------------------------------

    /// Template and prompt-pack files of the installed, approved version.
    pub async fn list_contents(&self, package_id: &str) -> SkillResult<Vec<(ContentKind, String)>> {
        let (_, row) = self.verified_active(package_id).await?;
        Ok(row
            .version
            .manifest
            .contents
            .files()
            .into_iter()
            .map(|(k, p)| (k, p.to_string()))
            .collect())
    }

    /// Read one declared template or prompt-pack file of the installed,
    /// approved version. The bytes returned are exactly the approved bytes.
    /// Templates are opaque here; the consumer validates their shape.
    pub async fn read_content(&self, package_id: &str, path: &str) -> SkillResult<Vec<u8>> {
        let (_, row) = self.verified_active(package_id).await?;
        let normal =
            crate::paths::normalize_relative(path).map_err(|r| SkillError::path(path, r))?;
        if !row
            .version
            .manifest
            .contents
            .files()
            .iter()
            .any(|(_, p)| *p == normal)
        {
            return Err(SkillError::not_found(
                "package content",
                format!("{package_id}:{normal}"),
            ));
        }
        self.read_approved_file(&row, &normal).await
    }

    /// Read a file of an approved version and insist that it still has the hash recorded at approval.
    pub(crate) async fn read_approved_file(
        &self,
        row: &VersionRow,
        package_relative: &str,
    ) -> SkillResult<Vec<u8>> {
        let Some(entry) = row
            .version
            .files
            .iter()
            .find(|f| f.path == package_relative)
            .cloned()
        else {
            return Err(SkillError::not_found("file", package_relative));
        };
        let root = self.abs(&row.install_dir);
        let max = self.limits.max_read_bytes;
        let rel = package_relative.to_string();
        let bytes = blocking(move || read_within(&root, &rel, max)).await?;
        if sha256_hex(&bytes) != entry.sha256 {
            let reason = format!("{package_relative} changed between verification and reading");
            self.quarantine(&row.version.package_id, &row.version.version, &reason)
                .await?;
            return Err(SkillError::Quarantined {
                package: row.version.package_id.clone(),
                version: row.version.version.clone(),
                reason,
            });
        }
        Ok(bytes)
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
