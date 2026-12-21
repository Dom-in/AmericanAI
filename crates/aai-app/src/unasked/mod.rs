//! What each employee may do without asking, for the Permissions screen.
//!
//! * The answers come from the gatekeeper: every line is a few example calls
//!   ([`lines`]) put to [`aai_tools::ToolRegistry::preview`], the code that
//!   decides the real calls, under the rules a run of this employee would get
//!   ([`aai_workforce::RegistryTools::look_context`]). There is no second copy
//!   of the rules here, and `tests` compares both for every tool.
//! * [`AppCore::unasked_set`] gives or takes an ability. Only a signed-in
//!   person may; what is taken is gone at once, also for work under way.
//! * [`export`] writes the list as a file.
//!
//! The answers are for an ordinary task somebody follows in the app. In work
//! an automation started nearly everything is refused; the one thing that may
//! differ between employees, [`UnaskedView::reads_in_automations`], is asked of
//! the gatekeeper too. What else is stricter in some tasks (plan first, "ask
//! me first" of a job, the network limit of a downloaded skill) is said beside
//! the list.

mod abilities;
pub mod export;
pub mod lines;
#[cfg(test)]
mod tests;

pub use abilities::{Ability, AbilityState};
pub use lines::{Group, Line};

use crate::AppCore;
use crate::extensions::grants::{
    Held, also_in_effect, match_tool_use, same_as_named, without_effect,
};
use crate::grant_choices::automation_work;
use crate::plan_first::PlanScope;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{ApprovalPolicy, CoreError, CoreResult};
use aai_org::EmploymentStatus;
use aai_security::{Action, Actor};
use aai_staffing::{ChainStep, ConnectionStatus, Support, TryTarget};
use aai_tools::{AskReason, Preview, PreviewAnswer, ToolContext, Workspace};
use aai_workforce::{PlanFirstMode, RunGrantContext};
use serde::Serialize;
use serde_json::json;

/// Where the example calls point. A folder of its own under the workspaces
/// folder, so no company's files are named and nothing in them is looked at.
const EXAMPLE_WORKSPACE: &str = "example-for-permissions";

/// The answer for a line or a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// Does it without asking.
    Alone,
    /// Waits for a person each time.
    Asks,
    /// Refused; nobody is asked.
    Never,
    /// Some of it one way, some another.
    Depends,
}

/// Why. The screen has a sentence for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// The company's approval setting lets it through.
    Routine,
    /// The company's approval setting asks.
    Policy,
    /// The employee's own rule, stricter than the company's, asks.
    OwnRule,
    /// It depends on the repository: where the owner chose that pull requests
    /// open by themselves, nobody is asked.
    RepositoryChoice,
    /// It can wipe things: asked every time, whatever is set.
    Destructive,
    /// Asked every time; no standing permission can cover it.
    EveryTime,
    /// The tool itself waits for a person.
    Tool,
    /// Something in front of the setting asks.
    Other,
    /// The employee was not given this.
    NotGiven,
    /// The company does not allow it for anyone.
    CompanyOff,
    /// Nobody can be given this.
    Nobody,
    /// The employee has no abilities at all.
    NoAbilities,
    /// A fixed rule refuses it.
    Blocked,
    /// The lines or calls differ.
    Mixed,
    /// It could not be judged from an example; the real call decides.
    CallDetails,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineAnswer {
    pub key: String,
    /// For a tool without a text of its own.
    pub tool_name: Option<String>,
    /// The connected app it belongs to.
    pub app: Option<String>,
    pub answer: Answer,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupAnswer {
    pub group: Group,
    pub answer: Answer,
    pub lines: Vec<LineAnswer>,
    /// What a person can switch in this group.
    pub abilities: Vec<AbilityState>,
}

/// An outside agent program that does an employee's work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutsideAgent {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    Employed,
    /// On leave: does nothing until it is back.
    Suspended,
    Left,
}

/// One employee's answers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnaskedView {
    pub employee: EmployeeId,
    pub name: String,
    pub company: CompanyId,
    pub standing: Standing,
    /// When this employee asks: the company's setting, or their own if stricter.
    pub policy: ApprovalPolicy,
    pub company_policy: ApprovalPolicy,
    /// Everything is stopped now; the answers are for when it is released.
    pub stopped: bool,
    /// Its tasks are done by this program, which does not ask the gatekeeper.
    pub outside_agent: Option<OutsideAgent>,
    /// When a task needs an approved plan before anything is changed.
    pub plan_first: Option<PlanFirstMode>,
    /// False while they hold nothing: their work then needs no AI that can
    /// use tools.
    pub uses_tools: bool,
    /// Held, but without effect until they are given something.
    pub without_effect: Vec<Held>,
    /// The AI they ask first, if it is connected.
    pub first_ai: Option<FirstAi>,
    pub groups: Vec<GroupAnswer>,
    /// Opens, lists and searches ordinary files alone also in work an
    /// automation started. Everything else without a permission of its own is
    /// refused there, and what can wipe work waits.
    pub reads_in_automations: bool,
    /// Refused for every employee.
    pub for_everyone: Vec<LineAnswer>,
}

/// The AI an employee asks first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FirstAi {
    pub name: String,
    /// Whether it can use tools, as far as this app knows.
    pub tools: Support,
}

/// All of them the same, or it depends.
fn merge(answers: impl IntoIterator<Item = (Answer, Reason)>) -> Option<(Answer, Reason)> {
    let mut answers = answers.into_iter();
    let first = answers.next()?;
    let (mut answer, mut reason) = first;
    for (a, r) in answers {
        if a != answer {
            answer = Answer::Depends;
        }
        if r != reason {
            reason = Reason::Mixed;
        }
    }
    Some((answer, reason))
}

impl AppCore {
    fn example_workspace(&self) -> CoreResult<Workspace> {
        let root = self.folders.workspaces().join(EXAMPLE_WORKSPACE);
        let file = root.join(lines::EXAMPLE_FILE);
        let made = std::fs::create_dir_all(root.join(lines::EXAMPLE_FOLDER)).and_then(|()| {
            if file.exists() {
                Ok(())
            } else {
                std::fs::write(&file, "")
            }
        });
        made.map_err(|e| {
            CoreError::Internal(format!(
                "cannot create the example folder {}: {e}",
                root.display()
            ))
        })?;
        Workspace::new(&root).map_err(CoreError::from)
    }

    /// What `preview` says, in the screen's words. `asks_by` is whose rule
    /// asks when the approval policy does.
    fn explain(
        &self,
        preview: &Preview,
        effective: &[String],
        allowed: &[String],
        asks_by: Reason,
    ) -> (Answer, Reason) {
        match &preview.answer {
            PreviewAnswer::Alone { .. } => (Answer::Alone, Reason::Routine),
            PreviewAnswer::Asks { why, .. } => (
                Answer::Asks,
                match why {
                    AskReason::Destructive => Reason::Destructive,
                    AskReason::EveryTime => Reason::EveryTime,
                    AskReason::Tool => Reason::Tool,
                    AskReason::Policy => asks_by,
                    AskReason::Other => Reason::Other,
                },
            ),
            PreviewAnswer::Never {
                missing: Some(p), ..
            } => (Answer::Never, abilities::why_missing(p, effective, allowed)),
            PreviewAnswer::Never {
                decision:
                    aai_tools::AuditDecision::InvalidArguments | aai_tools::AuditDecision::UnknownTool,
                ..
            } => (Answer::Depends, Reason::CallDetails),
            PreviewAnswer::Never { .. } => (Answer::Never, Reason::Blocked),
        }
    }

    /// Whether the owner chose for a repository of `company` that pull
    /// requests open by themselves, as the gatekeeper reads it.
    async fn pull_requests_by_itself(&self, company: CompanyId) -> CoreResult<bool> {
        let permission = self.finish_permission();
        let repos = self.git.list_company_repositories(company).await;
        for repo in repos.map_err(|e| CoreError::Internal(e.to_string()))? {
            if permission.for_engine(&repo, company).await?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn line_answer(
        &self,
        ctx: &ToolContext,
        line: &Line,
        effective: &[String],
        allowed: &[String],
        asks_by: Reason,
    ) -> CoreResult<(Answer, Reason)> {
        let mut answers = Vec::with_capacity(line.calls.len());
        for (tool, args) in &line.calls {
            let preview = self.tools.preview(ctx, tool, args).await;
            answers.push(self.explain(&preview, effective, allowed, asks_by));
        }
        merge(answers).ok_or_else(|| CoreError::Internal("a line without calls".into()))
    }

    /// What `employee` does alone, asks for and may never do. The caller
    /// authorises the read ([`AppCore::reading`]).
    pub async fn unasked_view(&self, employee: EmployeeId) -> CoreResult<UnaskedView> {
        let e = self.org.get_employee(employee).await?;
        let company = self.org.get_company(e.company_id).await?;
        // Runs of work set up without tools are offered none, whatever is held.
        let uses_tools = crate::team_chat::runs_with_tools(&self.org, &e).await?;
        let effective = if uses_tools {
            self.org.effective_tools(employee).await?
        } else {
            Vec::new()
        };
        let allowed = &company.policy.allowed_tools;
        let company_policy = company.policy.approval_policy;
        let policy = self.org.approval_policy_of(employee).await?;
        let asks_by = if policy == company_policy {
            Reason::Policy
        } else {
            Reason::OwnRule
        };
        let example = self.example_workspace()?;
        let mut ctx = self
            .run_rules
            .look_context(
                employee,
                company.id,
                example.clone(),
                RunGrantContext::default(),
            )
            .await?;
        let mut automation = self
            .run_rules
            .look_context(employee, company.id, example, automation_work(Vec::new()))
            .await?;
        if !uses_tools {
            ctx.permissions = Default::default();
            automation.permissions = Default::default();
        }
        let apps = self.mcp_slugs().await?;
        let descriptors = self.tools.descriptors();
        let by_itself = self.pull_requests_by_itself(company.id).await?;

        let mut groups: Vec<GroupAnswer> = Vec::new();
        let mut for_everyone = Vec::new();
        let mut reads_in_automations = false;
        for line in lines::lines(&descriptors) {
            if line.key == lines::READ_FILES {
                let (answer, _) = self
                    .line_answer(&automation, &line, &effective, allowed, asks_by)
                    .await?;
                reads_in_automations = answer == Answer::Alone;
            }
            let (answer, reason) = self
                .line_answer(&ctx, &line, &effective, allowed, asks_by)
                .await?;
            // What nobody can be given is no fact about this employee.
            let reason = match reason {
                Reason::NotGiven | Reason::NoAbilities | Reason::CompanyOff
                    if line.for_everyone =>
                {
                    Reason::Nobody
                }
                other => other,
            };
            // No example call has a repository. Where one of the company's has
            // this choice, the answer depends on which it is.
            let (answer, reason) = if by_itself
                && answer == Answer::Asks
                && lines::OPENS_BY_ITSELF.contains(&&*line.key)
            {
                (Answer::Depends, Reason::RepositoryChoice)
            } else {
                (answer, reason)
            };
            let shown = LineAnswer {
                app: line.tool.as_ref().and_then(|(_, permission)| {
                    apps.iter()
                        .find(|(p, _)| p == permission)
                        .map(|(_, name)| name.clone())
                }),
                tool_name: line.tool.map(|(name, _)| name),
                key: line.key,
                answer,
                reason,
            };
            if line.for_everyone {
                for_everyone.push(shown);
            } else if reason == Reason::Nobody {
                // A tool this version gives to nobody is not news about
                // this employee.
            } else if let Some(g) = groups.iter_mut().find(|g| g.group == line.group) {
                g.lines.push(shown);
            } else {
                groups.push(GroupAnswer {
                    group: line.group,
                    answer,
                    lines: vec![shown],
                    abilities: Vec::new(),
                });
            }
        }
        for g in &mut groups {
            if let Some((answer, _)) = merge(g.lines.iter().map(|l| (l.answer, l.reason))) {
                g.answer = answer;
            }
            g.abilities = abilities::states(g.group, &descriptors, &effective, allowed);
        }
        groups.sort_by_key(|g| lines::GROUPS.iter().position(|o| *o == g.group));

        let outside_agent = match self.ext_agent_staffing(employee).await? {
            None => None,
            Some(id) => Some(OutsideAgent {
                name: self.ext_agent_spec(&id).await?.0.display_name,
                id,
            }),
        };
        let plan_first = match self.plan_first_mode(PlanScope::Employee(employee)).await? {
            Some(mode) => Some(mode),
            None => self.plan_first_mode(PlanScope::Company(company.id)).await?,
        };
        Ok(UnaskedView {
            employee,
            name: e.name.clone(),
            company: company.id,
            standing: if !e.is_employed() {
                Standing::Left
            } else if e.status == EmploymentStatus::Suspended {
                Standing::Suspended
            } else {
                Standing::Employed
            },
            policy,
            company_policy,
            stopped: self
                .emergency_stop
                .load(std::sync::atomic::Ordering::SeqCst),
            outside_agent,
            plan_first: plan_first.filter(|m| *m != PlanFirstMode::Off),
            uses_tools,
            without_effect: self
                .held_labels(without_effect(&e.profile, allowed))
                .await?,
            first_ai: self.first_ai(employee).await?,
            groups,
            reads_in_automations,
            for_everyone,
        })
    }

    async fn held_labels(&self, tools: Vec<String>) -> CoreResult<Vec<Held>> {
        if tools.is_empty() {
            return Ok(Vec::new());
        }
        let mut names = self.mcp_slugs().await?;
        names.extend(self.skill_grants_available().await?);
        let held = tools.into_iter().map(|tool| Held {
            label: names
                .iter()
                .find(|(t, _)| *t == tool)
                .map_or_else(|| tool.clone(), |(_, name)| name.clone()),
            tool,
        });
        Ok(held.collect())
    }

    /// The first model of the employee's chain, when it is connected.
    async fn first_ai(&self, employee: EmployeeId) -> CoreResult<Option<FirstAi>> {
        let chain = self
            .staffing
            .chain(employee)
            .await
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        let Some(target) = chain
            .as_ref()
            .and_then(|c| c.chain.steps.iter().find_map(ChainStep::as_try))
            .map(|t| &t.target)
        else {
            return Ok(None);
        };
        Ok(self
            .connected_pool()
            .await?
            .entries
            .iter()
            .find(|e| {
                let here = match target {
                    TryTarget::Provider { provider, .. } => {
                        e.status == ConnectionStatus::Ready && e.facts.key.provider == *provider
                    }
                    TryTarget::Account { account_id, .. } | TryTarget::Local { account_id, .. } => {
                        e.connection_id == *account_id
                    }
                };
                here && e.facts.key.model_id == target.model_id()
            })
            .map(|e| FirstAi {
                name: e.facts.display_name.clone(),
                tools: e.facts.tools(),
            }))
    }

    /// Give `employee` an ability or take it back. A signed-in person only;
    /// authorised and audited. Taking back reaches work already under way.
    pub async fn unasked_set(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        ability: Ability,
        on: bool,
    ) -> CoreResult<()> {
        self.unasked_switch(actor, employee, ability, on, &[]).await
    }

    /// [`AppCore::unasked_set`] after the screen named what else comes into
    /// effect ([`UnaskedView::without_effect`]). Refused when it did not.
    pub async fn unasked_switch(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        ability: Ability,
        on: bool,
        named: &[String],
    ) -> CoreResult<()> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can change what an employee may do".into(),
            ));
        }
        let action = if on {
            Action::EmployeeGrantPermissions
        } else {
            Action::EmployeeUpdate
        };
        let mut details = json!({ "change": "ability", "ability": ability, "granted": on });
        let e = self.org.get_employee(employee).await?;
        let policy = self.org.get_company(e.company_id).await?.policy;
        let mut profile = e.profile;
        let mut also = Vec::new();
        if on {
            also = also_in_effect(&profile, &policy.allowed_tools, ability.given());
            details["also_in_effect"] = json!(also);
        }
        let change = async {
            same_as_named(&also, ability.given(), if on { named } else { &[] })?;
            ability.apply(&mut profile.tool_permissions, &policy.allowed_tools, on)?;
            let outside = crate::ext_agents::staffed_on(&self.db, employee)
                .await?
                .is_some();
            match_tool_use(&mut profile, on, outside);
            self.org.update_profile(employee, profile).await?;
            Ok(())
        };
        let changed = self
            .employee_change(actor, employee, action, details, change)
            .await;
        // Also after an error: it only ever narrows to what is stored.
        self.run_rules.take_back(employee).await?;
        changed
    }
}
