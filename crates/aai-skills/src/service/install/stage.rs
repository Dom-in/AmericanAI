//! Staging: fetch, copy or extract a package and prepare it for the scan.

use super::*;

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

    pub(super) async fn stage_in(
        &self,
        scratch: &Path,
        fetched: Fetched,
        opts: &StageOptions,
    ) -> SkillResult<PackageVersion> {
        let mut prepared = self
            .ingest_and_prepare(scratch, fetched, opts.archive_sha256.clone())
            .await?;
        if let Some(official) = &opts.official {
            official.apply(&mut prepared)?;
        }
        let id = prepared.manifest.id.clone();
        let version = prepared.manifest.version.clone();

        if !opts.first_party && opts.official.is_none() && id.starts_with(FIRST_PARTY_PREFIX) {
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

    pub(super) async fn ingest_and_prepare(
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
}
