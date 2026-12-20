//! Skill packages, as the owner installs, reviews, switches and assigns them.
//!
//! A skill reaches an employee only when its package is approved, enabled
//! and intact, the skill is assigned to the employee (the built-in skills
//! are assigned to everyone; an installed package is assigned to nobody) and
//! the company and the employee both hold `skill.<package>/<name>` (see
//! `grants`).
//!
//! Installing is two decisions: the owner points at a folder or `.zip`, which
//! is copied, inventoried and scanned (nothing in it runs) and waits for
//! review; then the owner approves the exact content they reviewed (its hash)
//! and grants any subset of the permissions it asked for, or rejects it.
//! Every change is authorised (`package.install`) and recorded in the audit
//! trail before it is applied; a change that is then refused is recorded as
//! failed.

use crate::AppCore;

use crate::extensions::mcp::decided_by;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_skills::{
    Approval, Assignment, OFFICIAL_SKILL_PREFIX, Package, Permissions, Review, Scope, SkillInfo,
    SkillRef, VersionState,
};
pub use aai_skills::{
    Assignment as SkillAssignment, Package as SkillPackage, Permissions as SkillPermissions,
    Review as SkillReview,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// One version of a package that is not the installed one, waiting or kept.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OtherVersion {
    pub version: String,
    pub state: VersionState,
    /// Why it was rejected or quarantined.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkillPackageView {
    pub package: Package,
    /// Skills of the installed (approved, active) version.
    pub skills: Vec<SkillInfo>,
    pub assignments: Vec<Assignment>,
    pub other_versions: Vec<OtherVersion>,
    /// What the owner granted the installed version (empty when nothing is installed).
    pub granted: Permissions,
}

/// Where a skill is assigned, as the owner chooses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum AssignScope {
    Global,
    Company(CompanyId),
    Department(DepartmentId),
    Employee(EmployeeId),
}

/// The grant a company and an employee need for a skill.
pub fn skill_permission(package_id: &str, name: &str) -> String {
    format!("skill.{package_id}/{name}")
}

impl AppCore {
    pub async fn skill_packages(&self) -> CoreResult<Vec<SkillPackageView>> {
        let mut out = Vec::new();
        for package in self.skills.list_packages().await? {
            let skills = match &package.active_version {
                Some(v) => self.skills.skills_in_version(&package.id, v).await?,
                None => Vec::new(),
            };
            let mut other_versions = Vec::new();
            for v in self.skills.versions(&package.id).await? {
                if Some(&v.version) != package.active_version.as_ref() {
                    other_versions.push(OtherVersion {
                        version: v.version,
                        state: v.state,
                        reason: v.state_reason,
                    });
                }
            }
            let granted = self.skills.granted_permissions(&package.id).await?;
            out.push(SkillPackageView {
                assignments: self.skills.assignments(Some(&package.id)).await?,
                skills,
                other_versions,
                granted,
                package,
            });
        }
        Ok(out)
    }

    /// Everything the owner needs to decide on one version: manifest, files,
    /// scan findings, requested permissions, publisher and, for an update,
    /// what changes.
    pub async fn skill_review(&self, package_id: &str, version: &str) -> CoreResult<Review> {
        Ok(self.skills.review(package_id, version).await?)
    }

    /// Copy a package or skill folder, or a `.zip`, from this computer into
    /// review. Nothing in it runs and no employee sees it until it is approved.
    pub async fn skill_stage(&self, actor: &Actor, path: &str) -> CoreResult<Review> {
        let path = path.trim().trim_matches('"');
        if path.is_empty() {
            return Err(CoreError::Invalid("choose a folder or a .zip file".into()));
        }
        let p = Path::new(path);
        if !p.is_absolute() {
            return Err(CoreError::Invalid(
                "give the full path of the folder or .zip file".into(),
            ));
        }
        let meta = tokio::fs::metadata(p)
            .await
            .map_err(|e| CoreError::Invalid(format!("{path} cannot be read: {e}")))?;
        let archive = meta.is_file();
        if archive && !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
            return Err(CoreError::Invalid(
                "only a folder or a .zip file can be installed".into(),
            ));
        }
        let resource = Resource::Package {
            name: path.to_string(),
        };
        self.authorise_skills(actor, &resource, "stage", json!({ "path": path }))
            .await?;
        let staged = if archive {
            self.skills.stage_archive(p).await
        } else {
            self.skills.stage_folder(p).await
        };
        let staged = staged.map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "stage", &staged)
            .await;
        let v = staged?;
        self.skill_review(&v.package_id, &v.version).await
    }

    /// Approve the reviewed content (`content_hash`) of a waiting version,
    /// granting `granted` (any subset of what it asked for). Serious scan
    /// findings must be acknowledged. The new version becomes the installed one.
    pub async fn skill_approve(
        &self,
        actor: &Actor,
        package_id: &str,
        version: &str,
        content_hash: &str,
        granted: Permissions,
        acknowledge_findings: bool,
    ) -> CoreResult<Package> {
        let resource = package_resource(package_id);
        self.authorise_skills(
            actor,
            &resource,
            "approve",
            json!({
                "version": version,
                "content_hash": content_hash,
                "granted": granted,
                "acknowledge_findings": acknowledge_findings,
            }),
        )
        .await?;
        // Network hosts are what a package's skills may reach: only a person
        // grants them, never an agent or an automation, whatever its role.
        if !granted.network_hosts.is_empty() && !actor.is_human() {
            let refused: CoreResult<Package> = Err(CoreError::PermissionDenied(format!(
                "only a person can grant a package network access ({})",
                granted
                    .network_hosts
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
            self.audit_skill_failure(actor, &resource, "approve", &refused)
                .await;
            return refused;
        }
        let approval = Approval {
            content_hash: content_hash.to_string(),
            granted,
            approved_by: decided_by(actor),
            acknowledge_findings,
        };
        let r = self
            .skills
            .approve(package_id, version, approval)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "approve", &r)
            .await;
        r?;
        // A download that employees were waiting for (see `skill_moved`).
        if let Some(name) = package_id.strip_prefix(OFFICIAL_SKILL_PREFIX)
            && aai_skills::MOVED_BUILTINS.contains(&name)
            && let Err(e) = self.keep_moved_skill(name).await
        {
            tracing::error!(error = %e, skill = name, "the skill is installed, but who had it before could not be carried over; tried again at the next start");
        }
        Ok(self.skills.package(package_id).await?)
    }

    /// Decline a waiting version; its files are deleted, the record is kept.
    pub async fn skill_reject(
        &self,
        actor: &Actor,
        package_id: &str,
        version: &str,
        reason: &str,
    ) -> CoreResult<()> {
        let reason = match reason.trim() {
            "" => "rejected by the owner",
            r => r,
        };
        let resource = package_resource(package_id);
        self.authorise_skills(
            actor,
            &resource,
            "reject",
            json!({ "version": version, "reason": reason }),
        )
        .await?;
        let r = self
            .skills
            .reject(package_id, version, reason)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "reject", &r)
            .await;
        r.map(|_| ())
    }

    /// Remove a package, its files and its assignments. Built-in packages
    /// can only be switched off. Grants that name its skills stay and give nothing.
    pub async fn skill_uninstall(&self, actor: &Actor, package_id: &str) -> CoreResult<()> {
        let resource = package_resource(package_id);
        self.authorise_skills(actor, &resource, "uninstall", json!({}))
            .await?;
        let r = self
            .skills
            .uninstall(package_id)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "uninstall", &r)
            .await;
        r
    }

    /// Switch a package on or off. Off: employees get nothing from it;
    /// files, approval and assignments are kept. Authorised and audited.
    pub async fn skill_package_set_enabled(
        &self,
        actor: &Actor,
        package_id: &str,
        enabled: bool,
    ) -> CoreResult<Package> {
        let resource = package_resource(package_id);
        let change = if enabled { "enable" } else { "disable" };
        self.authorise_skills(actor, &resource, change, json!({}))
            .await?;
        let r = self
            .skills
            .set_package_enabled(package_id, enabled)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "set_enabled", &r)
            .await;
        r
    }

    /// Switch a skill on (`enabled`) or explicitly off for everyone, a
    /// company, a department or an employee. The most specific assignment
    /// wins; an employee still needs the `skill.` grant from both sides.
    pub async fn skill_assign(
        &self,
        actor: &Actor,
        package_id: &str,
        name: &str,
        scope: AssignScope,
        enabled: bool,
    ) -> CoreResult<Vec<Assignment>> {
        let scope = self.skill_scope(scope).await?;
        let skill = self.installed_skill(package_id, name).await?;
        let resource = package_resource(package_id);
        self.authorise_skills(
            actor,
            &resource,
            "assign",
            json!({ "skill": name, "scope": scope, "enabled": enabled }),
        )
        .await?;
        let r = self
            .skills
            .assign(&skill, &scope, enabled)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "assign", &r)
            .await;
        r?;
        Ok(self.skills.assignments(Some(package_id)).await?)
    }

    /// Remove an assignment; what applies then is the next less specific one.
    pub async fn skill_unassign(
        &self,
        actor: &Actor,
        package_id: &str,
        name: &str,
        scope: AssignScope,
    ) -> CoreResult<Vec<Assignment>> {
        let scope = match scope {
            // Removing needs no live target: the company or employee may be gone.
            AssignScope::Global => Scope::Global,
            AssignScope::Company(c) => Scope::Company(c.to_string()),
            AssignScope::Department(d) => Scope::Department(d.to_string()),
            AssignScope::Employee(e) => Scope::Employee(e.to_string()),
        };
        let skill = SkillRef::new(package_id, name);
        let resource = package_resource(package_id);
        self.authorise_skills(
            actor,
            &resource,
            "unassign",
            json!({ "skill": name, "scope": scope }),
        )
        .await?;
        let r = self
            .skills
            .unassign(&skill, &scope)
            .await
            .map_err(CoreError::from);
        self.audit_skill_failure(actor, &resource, "unassign", &r)
            .await;
        if !r? {
            return Err(CoreError::NotFound {
                entity: "skill assignment",
                id: format!("{package_id}/{name}"),
            });
        }
        Ok(self.skills.assignments(Some(package_id)).await?)
    }

    /// `(permission, label)` of every skill of every installed package.
    pub(crate) async fn skill_grants_available(&self) -> CoreResult<Vec<(String, String)>> {
        let mut out = Vec::new();
        for p in self.skill_packages().await? {
            for s in p.skills {
                out.push((
                    skill_permission(&p.package.id, &s.skill.name),
                    format!("{} ({})", s.skill.name, p.package.name),
                ));
            }
        }
        Ok(out)
    }

    /// The scope as the skills store names it, after checking it exists.
    async fn skill_scope(&self, scope: AssignScope) -> CoreResult<Scope> {
        Ok(match scope {
            AssignScope::Global => Scope::Global,
            AssignScope::Company(c) => {
                self.org.get_company(c).await?;
                Scope::Company(c.to_string())
            }
            AssignScope::Department(d) => {
                self.org.get_department(d).await?;
                Scope::Department(d.to_string())
            }
            AssignScope::Employee(e) => {
                self.org.get_employee(e).await?;
                Scope::Employee(e.to_string())
            }
        })
    }

    async fn installed_skill(&self, package_id: &str, name: &str) -> CoreResult<SkillRef> {
        let package = self.skills.package(package_id).await?;
        let Some(version) = package.active_version else {
            return Err(CoreError::Conflict(format!(
                "{} has no installed version",
                package.name
            )));
        };
        let found = self
            .skills
            .skills_in_version(package_id, &version)
            .await?
            .into_iter()
            .any(|s| s.skill.name == name);
        if !found {
            return Err(CoreError::NotFound {
                entity: "skill",
                id: format!("{package_id}/{name}"),
            });
        }
        Ok(SkillRef::new(package_id, name))
    }

    pub(crate) async fn authorise_skills(
        &self,
        actor: &Actor,
        resource: &Resource,
        change: &str,
        mut detail: Value,
    ) -> CoreResult<()> {
        detail["skills"] = json!(change);
        self.security
            .require_and_record(actor, Action::PackageInstall, resource, detail)
            .await?;
        Ok(())
    }

    pub(crate) async fn audit_skill_failure<T>(
        &self,
        actor: &Actor,
        resource: &Resource,
        change: &str,
        outcome: &CoreResult<T>,
    ) {
        let Err(e) = outcome else { return };
        let entry = AuditEntry::new(
            actor,
            Action::PackageInstall,
            resource,
            AuditOutcome::Failed,
        )
        .with_reason(e.to_string())
        .with_details(json!({ "skills": change }));
        if let Err(audit) = self.security.audit().record(entry).await {
            tracing::error!(error = %audit, change, "could not record that a skill change was not applied");
        }
    }
}

fn package_resource(package_id: &str) -> Resource {
    Resource::Package {
        name: package_id.to_string(),
    }
}
