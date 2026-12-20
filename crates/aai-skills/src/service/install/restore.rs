//! Going back to an earlier approved version, and how many are kept.

use super::*;

/// Earlier approved versions kept beside the installed one. Older ones are
/// removed, files and all, when a newer version is approved.
pub const KEPT_VERSIONS: usize = 5;

/// A person's decision to go back to one earlier approved version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreRequest {
    pub version: String,
    /// The content the person was shown. Must be the content approved for `version`.
    pub content_hash: String,
    /// The permissions the person was shown. Must be exactly what was
    /// granted to `version`: a restore never grants anything new.
    pub granted: Permissions,
}

impl SkillService {
    /// Make an earlier approved version the installed one again.
    ///
    /// Only a superseded version can be restored: one a person approved and
    /// a later approval replaced. Its files are verified against the hash
    /// approved for it (a mismatch quarantines it), and the permissions
    /// granted to *it* apply again in place of the current ones. The version
    /// restored from stays available, unless it was quarantined.
    pub async fn restore(
        &self,
        package_id: &str,
        request: &RestoreRequest,
    ) -> SkillResult<Package> {
        let row = self.version_row(package_id, &request.version).await?;
        let version = &request.version;
        if row.version.state == VersionState::Superseded {
            if row.version.approved_hash.as_deref() != Some(request.content_hash.as_str()) {
                return Err(SkillError::Conflict(format!(
                    "the content of {package_id} {version} is not what was shown; look at it again"
                )));
            }
            if row.version.granted.as_ref() != Some(&request.granted) {
                return Err(SkillError::Conflict(format!(
                    "the permissions of {package_id} {version} are not what was shown; look at it again"
                )));
            }
        }
        self.restore_row(package_id, row).await
    }

    /// Return to the previously approved version: [`restore`](Self::restore)
    /// for the package's own rollback target.
    pub async fn rollback(&self, package_id: &str) -> SkillResult<Package> {
        let package = self.package_row(package_id).await?;
        let Some(target) = package.previous_version else {
            return Err(SkillError::Conflict(format!(
                "{package_id} has no earlier approved version to roll back to"
            )));
        };
        let row = self.version_row(package_id, &target).await?;
        self.restore_row(package_id, row).await
    }

    async fn restore_row(&self, package_id: &str, row: VersionRow) -> SkillResult<Package> {
        let package = self.package_row(package_id).await?;
        let target = row.version.version.as_str();
        if package.first_party {
            return Err(SkillError::Conflict(format!(
                "{package_id} is built in and follows the application's version"
            )));
        }
        if row.version.state != VersionState::Superseded {
            return Err(SkillError::Conflict(format!(
                "{package_id} {target} is {}; it cannot be restored",
                row.version.state.as_str()
            )));
        }
        let approved_hash = row.version.approved_hash.clone().unwrap_or_default();
        if let Err(reason) = self.check_integrity(&row, &approved_hash).await? {
            self.quarantine(package_id, target, &reason).await?;
            return Err(SkillError::Quarantined {
                package: package_id.into(),
                version: target.into(),
                reason,
            });
        }
        let current = match &package.active_version {
            Some(c) => self.store.version(package_id, c).await?,
            None => None,
        };
        // Only an intact approved version is worth going back to.
        let new_previous = current
            .as_ref()
            .filter(|c| c.version.state == VersionState::Approved)
            .map(|c| c.version.version.as_str());
        let restored = self
            .store
            .restore_version(
                package_id,
                target,
                package.active_version.as_deref(),
                new_previous,
                (&row.version.manifest.name, &row.version.manifest.publisher),
            )
            .await?;
        if !restored {
            return Err(SkillError::Conflict(format!(
                "{package_id} {target} changed while it was being restored; try again"
            )));
        }
        let from = package
            .active_version
            .as_ref()
            .map(|c| format!(" from {c}"))
            .unwrap_or_default();
        self.record(
            "package_rolled_back",
            Some(package_id),
            Some(target),
            format!("{package_id} rolled back to {target}{from}"),
            json!({
                "from_version": package.active_version,
                "to_version": target,
                "granted": row.version.granted,
                "granted_before": current.and_then(|c| c.version.granted),
            }),
        )
        .await?;
        self.package(package_id).await
    }

    /// Drop the superseded versions beyond the newest [`KEPT_VERSIONS`] (by
    /// approval). The package's rollback target always stays.
    pub(super) async fn prune_superseded(
        &self,
        package_id: &str,
        previous: Option<&str>,
    ) -> SkillResult<()> {
        let mut old: Vec<VersionRow> = self
            .store
            .versions(package_id)
            .await?
            .into_iter()
            .filter(|r| r.version.state == VersionState::Superseded)
            .collect();
        old.sort_by_key(|r| {
            let is_previous = Some(r.version.version.as_str()) == previous;
            std::cmp::Reverse((is_previous, r.version.approved_at))
        });
        for row in old.iter().skip(KEPT_VERSIONS) {
            self.remove_version_files_and_row(row).await?;
        }
        Ok(())
    }
}
