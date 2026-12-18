//! Review decisions: approve, reject, enable, roll back and uninstall.

use super::*;

impl SkillService {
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
}
