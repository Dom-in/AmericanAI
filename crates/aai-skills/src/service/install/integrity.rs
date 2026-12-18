//! Integrity checks, quarantine and reading approved non-skill contents.

use super::*;

impl SkillService {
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
}
