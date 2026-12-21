//! Project detection, check plans, build settings and prerequisites
//! (aai-projectkit), per connected repository.
//!
//! Repository content is data: it is parsed or fenced, never followed. The
//! only processes started here are projectkit's fixed `--version` probes and,
//! after an install, the fixed registry read that refreshes PATH. Nothing is
//! ever installed without the owner's explicit Download click (see
//! [`install`]).

mod adapters;
pub mod gate;
#[cfg(test)]
mod gate_tests;
pub mod install;
pub(crate) mod path_refresh;

use crate::AppCore;
use aai_core::id::CompanyId;
use aai_core::{CoreError, CoreResult};
use aai_git::{ConnectedRepo, GitCli, RepositoryId};
use aai_org::OrgService;
use aai_projectkit::install::{DismissalBook, InstallService};
use aai_projectkit::rules::DEFAULT_RULES_BUDGET;
use aai_projectkit::{
    BuildSettings, CheckPlan, HostOs, PlanRecord, PrereqReport, ProjectProfile, ProjectStore,
    RulesPack, SystemDiskSpace, SystemProber, check_prerequisites, detect_project, read_git_facts,
    render_rules_pack,
};
use aai_security::{Action, Actor, Resource};
use aai_storage::Db;
use aai_tasks::TaskService;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub use aai_projectkit::RulesPack as ProjectRulesPack;
/// Types the command layer passes through.
pub use aai_projectkit::install::{Assignee, AssigneeOption, InstallRequest, InstallStatus};
pub use aai_projectkit::{BuildSettings as ProjectBuildSettings, CheckPlan as ProjectCheckPlan};
pub use aai_projectkit::{PlanRecord as ProjectPlanRecord, PrereqReport as ProjectPrereqReport};

const GB: u64 = 1024 * 1024 * 1024;

/// The projectkit services kept for the app's lifetime.
#[derive(Clone)]
pub struct ProjectSetup {
    pub store: ProjectStore,
    pub install: InstallService,
    /// "Remind me later", in memory for this session only.
    pub dismissals: DismissalBook,
    /// Runs the fixed prerequisite probes, here and in the gatekeeper.
    /// Tests replace it with a scripted one through [`gate::ProberSlot::set`].
    pub prober: Arc<gate::ProberSlot>,
    /// The companies owning the repositories a tool was reported missing
    /// for; the first owns the install request.
    missing_owner: Arc<Mutex<HashMap<String, Vec<CompanyId>>>>,
}

/// The gatekeeper's grant check with install pre-approvals in front of `inner`.
pub(crate) fn install_grants(
    setup: &ProjectSetup,
    inner: Arc<dyn aai_tools::GrantCheck>,
) -> gate::InstallGrants {
    gate::InstallGrants::new(inner, setup.install.clone(), setup.prober.clone())
}

impl ProjectSetup {
    pub(crate) fn new(
        db: &Db,
        org: OrgService,
        tasks: TaskService,
        notifications: aai_comms::NotificationService,
    ) -> Self {
        Self {
            store: ProjectStore::new(db),
            install: InstallService::new(
                db,
                Arc::new(adapters::OrgAssignees(org)),
                Arc::new(adapters::TaskSink(tasks)),
                Arc::new(adapters::Notifier(notifications)),
            ),
            dismissals: DismissalBook::new(),
            prober: Arc::new(gate::ProberSlot::new(Arc::new(SystemProber::default()))),
            missing_owner: Arc::default(),
        }
    }
}

/// Everything the Project setup tab shows, in one read. `profile`, `plan`,
/// `prereqs` and `detected_at` are null until the repository was detected.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectSetupView {
    pub repository_id: RepositoryId,
    pub profile: Option<ProjectProfile>,
    pub plan: Option<PlanRecord>,
    pub build: BuildSettings,
    /// Free space on the build folder's drive now (whole GB), when it could be read.
    pub free_disk_gb: Option<u64>,
    /// Why the free space could not be read.
    pub free_disk_problem: Option<String>,
    pub prereqs: Option<PrereqReport>,
    pub detected_at: Option<DateTime<Utc>>,
}

fn by_whom(actor: &Actor, what: &str) -> CoreResult<String> {
    actor
        .human()
        .map(|h| h.user_id().to_string())
        .ok_or_else(|| CoreError::PermissionDenied(format!("only the signed-in owner can {what}")))
}

fn checkout(repo: &ConnectedRepo) -> CoreResult<std::path::PathBuf> {
    repo.local_path.clone().ok_or_else(|| {
        CoreError::Invalid(format!(
            "{} has no local clone yet; clone it before detecting how it is built",
            repo.full_name()
        ))
    })
}

impl AppCore {
    /// The company that owns a repository: through its project, or the only company.
    pub(crate) async fn repo_company(&self, repo: &ConnectedRepo) -> CoreResult<Option<CompanyId>> {
        if let Some(project) = repo.project_id {
            return Ok(Some(self.tasks.get_project(project).await?.company));
        }
        let companies = self.org.list_companies().await?;
        Ok(match companies.as_slice() {
            [only] => Some(only.id),
            _ => None,
        })
    }

    /// Authorise and record an owner change to a repository's project setup.
    async fn project_change(
        &self,
        actor: &Actor,
        repo: &ConnectedRepo,
        details: serde_json::Value,
    ) -> CoreResult<String> {
        let by = by_whom(actor, "change a project's setup")?;
        let (action, resource) = match self.repo_company(repo).await? {
            Some(c) => (Action::CompanyUpdate, Resource::Company(c)),
            None => (Action::PolicyChange, Resource::Policy),
        };
        let mut details = details;
        details["repository_id"] = json!(repo.id.to_string());
        self.security
            .require_and_record(actor, action, &resource, details)
            .await?;
        Ok(by)
    }

    async fn prereqs_for(&self, repo: &ConnectedRepo) -> CoreResult<Option<PrereqReport>> {
        let setup = &self.project_setup;
        let (Some(profile), Some(plan)) = (
            setup.store.profile(repo.id).await?,
            setup.store.plan(repo.id).await?,
        ) else {
            return Ok(None);
        };
        Ok(Some(
            check_prerequisites(
                &repo.full_name(),
                &profile.profile,
                &plan.effective,
                setup.prober.as_ref(),
            )
            .await,
        ))
    }

    /// The Project setup panel of one repository.
    pub async fn project_setup_get(&self, id: RepositoryId) -> CoreResult<ProjectSetupView> {
        let repo = self.git.get_repository(id).await?;
        let setup = &self.project_setup;
        let profile = setup.store.profile(id).await?;
        let plan = setup.store.plan(id).await?;
        let build = setup.store.build_settings(id).await?;
        let disk_path = build.target_dir.clone().or_else(|| repo.local_path.clone());
        let (free_disk_gb, free_disk_problem) = match disk_path {
            None => (
                None,
                Some("there is no build folder or local clone yet".into()),
            ),
            Some(p) => match aai_projectkit::DiskSpace::available_bytes(&SystemDiskSpace, &p) {
                Ok(bytes) => (Some(bytes / GB), None),
                Err(e) => (None, Some(e.to_string())),
            },
        };
        Ok(ProjectSetupView {
            repository_id: id,
            prereqs: self.prereqs_for(&repo).await?,
            detected_at: profile.as_ref().map(|p| p.detected_at),
            profile: profile.map(|p| p.profile),
            plan,
            build,
            free_disk_gb,
            free_disk_problem,
        })
    }

    /// Detect (again) how the repository is built, tested and contributed
    /// to. The owner's plan edit stays in force; a changed detection is
    /// flagged for them.
    pub async fn project_setup_detect(&self, id: RepositoryId) -> CoreResult<ProjectSetupView> {
        let repo = self.git.get_repository(id).await?;
        let root = checkout(&repo)?;
        let mut facts = read_git_facts(&GitCli::new(), &root).await?;
        facts
            .remote_default_branch
            .get_or_insert(repo.default_branch.clone());
        let head = facts.head_commit.clone();
        let detection =
            tokio::task::spawn_blocking(move || detect_project(&root, &facts, HostOs::current()))
                .await
                .map_err(|e| {
                    CoreError::Internal(format!("project detection did not finish: {e}"))
                })??;
        let now = Utc::now();
        let store = &self.project_setup.store;
        store
            .save_profile(id, &detection.profile, head.as_deref(), now)
            .await?;
        store.save_detected_plan(id, &detection.plan, now).await?;
        self.project_setup_get(id).await
    }

    /// Save the owner's edit of the check plan. A stale `revision` fails
    /// with `conflict`: reload and edit again.
    pub async fn project_plan_save(
        &self,
        actor: &Actor,
        id: RepositoryId,
        plan: CheckPlan,
        revision: i64,
    ) -> CoreResult<PlanRecord> {
        let repo = self.git.get_repository(id).await?;
        plan.validate()?;
        let by = self
            .project_change(
                actor,
                &repo,
                json!({ "project_setup": "plan_save", "revision": revision,
                        "steps": plan.steps.len() }),
            )
            .await?;
        Ok(self
            .project_setup
            .store
            .save_owner_plan(id, &plan, revision, &by, Utc::now())
            .await?)
    }

    /// Drop the owner's edit: the detected plan applies again.
    pub async fn project_plan_reset(
        &self,
        actor: &Actor,
        id: RepositoryId,
    ) -> CoreResult<PlanRecord> {
        let repo = self.git.get_repository(id).await?;
        let by = self
            .project_change(actor, &repo, json!({ "project_setup": "plan_reset" }))
            .await?;
        Ok(self
            .project_setup
            .store
            .reset_plan(id, &by, Utc::now())
            .await?)
    }

    /// Save the build settings, then read them back.
    pub async fn project_build_settings_set(
        &self,
        actor: &Actor,
        id: RepositoryId,
        settings: BuildSettings,
    ) -> CoreResult<BuildSettings> {
        let repo = self.git.get_repository(id).await?;
        settings.validate()?;
        let by = self
            .project_change(
                actor,
                &repo,
                json!({ "project_setup": "build_settings",
                        "target_dir": settings.target_dir,
                        "max_parallel_builds": settings.max_parallel_builds,
                        "min_free_disk_gb": settings.min_free_disk_gb }),
            )
            .await?;
        let store = &self.project_setup.store;
        store
            .set_build_settings(id, &settings, &by, Utc::now())
            .await?;
        Ok(store.build_settings(id).await?)
    }

    /// The plain-words prerequisite report of one repository.
    pub async fn project_prereqs_check(&self, id: RepositoryId) -> CoreResult<PrereqReport> {
        let repo = self.git.get_repository(id).await?;
        self.prereqs_for(&repo).await?.ok_or_else(|| {
            CoreError::Invalid(format!(
                "{} has not been detected yet; run Re-detect first",
                repo.full_name()
            ))
        })
    }

    /// The rules pack employees get for this repository, as they see it.
    pub async fn project_preview_rules(&self, id: RepositoryId) -> CoreResult<RulesPack> {
        let repo = self.git.get_repository(id).await?;
        let store = &self.project_setup.store;
        let (Some(profile), Some(plan)) = (store.profile(id).await?, store.plan(id).await?) else {
            return Err(CoreError::Invalid(format!(
                "{} has not been detected yet; run Re-detect first",
                repo.full_name()
            )));
        };
        Ok(render_rules_pack(
            &repo.full_name(),
            &profile.profile,
            &plan.effective,
            DEFAULT_RULES_BUDGET,
        ))
    }
}
