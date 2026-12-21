//! Which employees work through an external agent CLI, and the
//! repositories the owner trusts for CLIs that load repository
//! configuration. Both are set only by a verified person and audited.

use super::{gate, require_human, require_owner_for};
use crate::AppCore;
use aai_core::CoreResult;
use aai_core::event::EventBus;
use aai_core::id::{CompanyId, EmployeeId};
use aai_extagent::PERM_EXTERNAL_AGENT;
use aai_git::ConnectedRepo;
use aai_org::OrgService;
use aai_security::{Action, Actor, Resource};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

fn staffing_key(employee: EmployeeId) -> String {
    format!("ext_agent.staffing.{employee}")
}

const DEFAULT_KEY: &str = "ext_agent.default_for_new";

/// The owner hired this employee, or gave them agent apps, themselves: the
/// default may reach them (S136).
fn owner_confirmed_key(employee: EmployeeId) -> String {
    format!("ext_agent.owner_confirmed.{employee}")
}

/// Mark `employee` as the owner's own decision when `actor` is the owner and
/// the employee was given agent apps (`external_agent.run`) by that same
/// decision; nothing for anyone else.
///
/// Called after the hire or grant is done, so it never turns that into an
/// error (S144): if the mark cannot be written, the hire or grant stands and
/// is reported as done, and the owner's default agent app just does not
/// reach this employee (it fails closed) until it is set for them by hand.
/// The failure is logged.
pub(crate) async fn confirm_if_owner(
    db: &Db,
    actor: &Actor,
    employee: EmployeeId,
    tools: &[String],
) {
    if super::require_owner(actor).is_ok()
        && tools.iter().any(|t| t == PERM_EXTERNAL_AGENT)
        && let Err(error) = db
            .settings()
            .set(&owner_confirmed_key(employee), &true)
            .await
    {
        tracing::error!(
            employee = %employee,
            %error,
            "the owner's own hire could not be marked; the default agent app does not reach this employee until it is set for them"
        );
    }
}

/// Forget which agent app `employee` works through and that the owner gave
/// them one: both must be decided again.
pub(crate) async fn forget_agent_app(db: &Db, employee: EmployeeId) -> CoreResult<()> {
    db.settings()
        .set(&owner_confirmed_key(employee), &false)
        .await?;
    db.settings()
        .set(&staffing_key(employee), &None::<String>)
        .await?;
    Ok(())
}

/// The agent the owner chose for new employees, and since when.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct DefaultAgent {
    pub agent: String,
    since: DateTime<Utc>,
}

pub(super) async fn default_agent(db: &Db) -> CoreResult<Option<DefaultAgent>> {
    Ok(db
        .settings()
        .get::<Option<DefaultAgent>>(DEFAULT_KEY)
        .await?
        .flatten())
}

pub(super) async fn set_default_agent(db: &Db, agent: Option<&str>) -> CoreResult<()> {
    let value = agent.map(|agent| DefaultAgent {
        agent: agent.to_string(),
        since: Utc::now(),
    });
    db.settings().set(DEFAULT_KEY, &value).await?;
    Ok(())
}

/// The external agent an employee works through, if any: what was set for
/// them, or else the owner's default if they were hired after it was chosen,
/// may run agent apps (anyone else would only be refused at the launch gate),
/// and were hired or given agent apps by the owner. An employee someone else
/// hired or gave agent apps never reaches the owner's sign-in this way.
pub(crate) async fn staffed_on(db: &Db, employee: EmployeeId) -> CoreResult<Option<String>> {
    if let Some(set) = db
        .settings()
        .get::<Option<String>>(&staffing_key(employee))
        .await?
    {
        return Ok(set);
    }
    let Some(default) = default_agent(db).await? else {
        return Ok(None);
    };
    let org = OrgService::new(db.clone(), EventBus::default());
    let e = org.get_employee(employee).await?;
    let confirmed = db
        .settings()
        .get::<bool>(&owner_confirmed_key(employee))
        .await?
        .unwrap_or(false);
    let allowed = confirmed
        && e.created_at >= default.since
        && org
            .effective_tools(employee)
            .await?
            .iter()
            .any(|t| t == PERM_EXTERNAL_AGENT);
    Ok(allowed.then_some(default.agent))
}

/// A connected repository as the external-agents screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExtAgentRepo {
    pub repository_id: String,
    /// `owner/name`.
    pub name: String,
    /// Worktrees for external runs are made from the local clone.
    pub has_local_clone: bool,
    /// The owner trusts its repository configuration (CLAUDE.md, hooks,
    /// MCP settings) to be loaded by an external agent.
    pub trusted: bool,
}

impl AppCore {
    /// The external agent `employee` is staffed on, if any.
    pub async fn ext_agent_staffing(&self, employee: EmployeeId) -> CoreResult<Option<String>> {
        staffed_on(&self.db, employee).await
    }

    /// Staff an employee on an external agent CLI (`Some(agent id)`), or put
    /// them back on AmericanAI's own engine (`None`). Their tasks then run
    /// through that CLI, behind its launch gate.
    pub async fn ext_agent_set_staffing(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        agent: Option<&str>,
    ) -> CoreResult<()> {
        require_human(actor, "choose who works through an external agent")?;
        let e = self.org.get_employee(employee).await?;
        if let Some(agent) = agent {
            // A saved spec or a preset; the launch gate checks it is enabled.
            let (spec, _, _) = self.ext_agent_spec(agent).await?;
            // On the owner's own sign-in: their account and plan.
            require_owner_for(actor, &spec)?;
        }
        self.security
            .require_and_record(
                actor,
                Action::EmployeeUpdate,
                &Resource::Employee {
                    company: e.company_id,
                    employee: Some(employee),
                },
                json!({ "external_agent_staffing": agent }),
            )
            .await?;
        self.db
            .settings()
            .set(&staffing_key(employee), &agent)
            .await?;
        Ok(())
    }

    /// The company's connected repositories and whether each is trusted.
    pub async fn ext_agent_repos(&self, company: CompanyId) -> CoreResult<Vec<ExtAgentRepo>> {
        self.org.get_company(company).await?;
        let mut out = Vec::new();
        for repo in self.company_repos(company).await? {
            let id = repo.id.to_string();
            let trusted = self
                .db
                .settings()
                .get::<bool>(&gate::repo_trusted_key(company, &id))
                .await?
                .unwrap_or(false);
            out.push(ExtAgentRepo {
                name: format!("{}/{}", repo.owner, repo.name),
                has_local_clone: repo.local_path.is_some(),
                repository_id: id,
                trusted,
            });
        }
        Ok(out)
    }

    /// Repositories that belong to `company`: through their project, or
    /// every unassigned one when it is the only company.
    pub(crate) async fn company_repos(&self, company: CompanyId) -> CoreResult<Vec<ConnectedRepo>> {
        let mut out = Vec::new();
        for repo in self.git.list_repositories().await? {
            if self.repo_company(&repo).await? == Some(company) {
                out.push(repo);
            }
        }
        Ok(out)
    }

    /// The repository a task works in: its project's one repository with a
    /// local clone, or the company's only one. Anything else is the owner's
    /// to settle, and the reason says how.
    pub(crate) async fn task_repo(
        &self,
        task: &aai_tasks::Task,
    ) -> CoreResult<Result<ConnectedRepo, String>> {
        let mut repos: Vec<ConnectedRepo> = self
            .company_repos(task.company)
            .await?
            .into_iter()
            .filter(|r| r.local_path.is_some())
            .collect();
        if let Some(project) = task.project {
            repos.retain(|r| r.project_id == Some(project));
        }
        Ok(match repos.len() {
            1 => Ok(repos.remove(0)),
            0 => Err("no connected repository with a local clone belongs to this task's project or company; connect one before an external agent can work on it".into()),
            n => Err(format!(
                "{n} repositories could hold this work; put the task in a project with one repository"
            )),
        })
    }
}
