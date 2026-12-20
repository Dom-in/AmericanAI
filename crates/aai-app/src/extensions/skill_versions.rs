//! Going back to an earlier approved version of a skill package.
//!
//! Every version the owner approved keeps its own permission grant. Restoring
//! one puts back that version's files *and* that grant, so the owner is shown
//! both, with what changes against today, and the decision is bound to what
//! was shown (content hash and grant). Only a person restores (the security
//! layer refuses `package.install` to anyone else): it can bring back a
//! permission the current version does not have.

use crate::AppCore;
use aai_core::{CoreError, CoreResult};
use aai_security::{Actor, Resource};
use aai_skills::{Package, Permissions, RestoreRequest, VersionState};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;

/// One approved version of a package: the installed one or one kept to go back to.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ApprovedVersion {
    pub version: String,
    pub installed: bool,
    /// `restore` can make it the installed one.
    pub restorable: bool,
    pub approved_at: Option<DateTime<Utc>>,
    pub approved_by: Option<String>,
    /// The approved content; a restore must name it.
    pub content_hash: String,
    /// What was granted to this version; a restore must name it.
    pub granted: Permissions,
    /// Allowed again after a restore, not allowed now.
    pub regained: Permissions,
    /// Allowed now, not allowed after a restore.
    pub lost: Permissions,
    /// Skills in this version, by name.
    pub skills: Vec<String>,
}

impl AppCore {
    /// The approved versions of a package, most recently approved first.
    pub async fn skill_versions(&self, package_id: &str) -> CoreResult<Vec<ApprovedVersion>> {
        let package = self.skills.package(package_id).await?;
        let now = self.skills.granted_permissions(package_id).await?;
        let mut out = Vec::new();
        for v in self.skills.versions(package_id).await? {
            if !matches!(v.state, VersionState::Approved | VersionState::Superseded) {
                continue;
            }
            let granted = v.granted.unwrap_or_default();
            out.push(ApprovedVersion {
                installed: package.active_version.as_ref() == Some(&v.version),
                restorable: v.state == VersionState::Superseded && !package.first_party,
                approved_at: v.approved_at,
                approved_by: v.approved_by,
                content_hash: v.approved_hash.unwrap_or_default(),
                regained: granted.minus(&now),
                lost: now.minus(&granted),
                granted,
                skills: self
                    .skills
                    .skills_in_version(package_id, &v.version)
                    .await?
                    .into_iter()
                    .map(|s| s.skill.name)
                    .collect(),
                version: v.version,
            });
        }
        out.sort_by_key(|v| std::cmp::Reverse(v.approved_at));
        Ok(out)
    }

    /// Make an earlier approved version the installed one again, with the
    /// permissions granted to it then. `content_hash` and `granted` are what
    /// the person was shown; anything else is refused.
    pub async fn skill_version_restore(
        &self,
        actor: &Actor,
        package_id: &str,
        version: &str,
        content_hash: &str,
        granted: Permissions,
    ) -> CoreResult<Package> {
        let resource = Resource::Package {
            name: package_id.to_string(),
        };
        self.authorise_skills(
            actor,
            &resource,
            "restore",
            json!({ "version": version, "content_hash": content_hash, "granted": granted }),
        )
        .await?;
        let request = RestoreRequest {
            version: version.to_string(),
            content_hash: content_hash.to_string(),
            granted,
        };
        let outcome = self
            .skills
            .restore(package_id, &request)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "restore", &outcome)
            .await;
        outcome
    }
}
