//! What each employee may do without asking, for the Permissions screen.
//!
//! * The answers come from the gatekeeper: every line is a few example calls
//!   ([`lines`]) put to [`aai_tools::ToolRegistry::preview`], the code that
//!   decides the real calls, under the rules a run of this employee would get
//!   ([`aai_workforce::RegistryTools::look_context`]). There is no second copy
//!   of the rules here, and `tests` compares both for every tool.
//! * [`AppCore::unasked_set`] gives or takes an ability. Only a signed-in
//!   person may; what is taken is gone at once, also for work under way.
//! * [`AppCore::unasked_set_rule`] gives one employee a stricter rule for when
//!   they ask than the company has. It can never be looser.
//! * [`export`] writes the list as a file.
//!
//! The answers are for an ordinary task somebody follows in the app. What is
//! stricter in some tasks (automations, plan first, "ask me first" of a job,
//! the network limit of a downloaded skill) is said beside the list.

mod abilities;
pub mod export;
pub mod lines;
#[cfg(test)]
mod tests;

pub use abilities::{Ability, AbilityState};
pub use lines::{Group, Line};

use crate::AppCore;
use crate::plan_first::PlanScope;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{ApprovalPolicy, CoreError, CoreResult};
use aai_org::EmploymentStatus;
use aai_security::{Action, Actor};
use aai_tools::{AskReason, Preview, PreviewAnswer, ToolContext, Workspace};
use aai_workforce::PlanFirstMode;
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
    /// When this employee asks: the stricter of the next two.
    pub policy: ApprovalPolicy,
    pub company_policy: ApprovalPolicy,
    /// The employee's own rule, from the job or set by a person.
    pub own_policy: Option<ApprovalPolicy>,
    /// Everything is stopped now; the answers are for when it is released.
    pub stopped: bool,
    /// Its tasks are done by this program, which does not ask the gatekeeper.
    pub outside_agent: Option<OutsideAgent>,
    /// When a task needs an approved plan before anything is changed.
    pub plan_first: Option<PlanFirstMode>,
    pub groups: Vec<GroupAnswer>,
    /// Refused for every employee.
    pub for_everyone: Vec<LineAnswer>,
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
        let root = self.workspaces.join(EXAMPLE_WORKSPACE);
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
        let effective = self.org.effective_tools(employee).await?;
        let allowed = &company.policy.allowed_tools;
        let company_policy = company.policy.approval_policy;
        let policy = self.org.approval_policy_of(employee).await?;
        let asks_by = if policy == company_policy {
            Reason::Policy
        } else {
            Reason::OwnRule
        };
        let ctx = self
            .run_rules
            .look_context(employee, company.id, self.example_workspace()?)
            .await?;
        let apps = self.mcp_slugs().await?;
        let descriptors = self.tools.descriptors();

        let mut groups: Vec<GroupAnswer> = Vec::new();
        let mut for_everyone = Vec::new();
        for line in lines::lines(&descriptors) {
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
            own_policy: e.profile.approval_policy,
            stopped: self
                .emergency_stop
                .load(std::sync::atomic::Ordering::SeqCst),
            outside_agent,
            plan_first: plan_first.filter(|m| *m != PlanFirstMode::Off),
            groups,
            for_everyone,
        })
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
        let change = async {
            let e = self.org.get_employee(employee).await?;
            let policy = self.org.get_company(e.company_id).await?.policy;
            let mut profile = e.profile;
            ability.apply(&mut profile.tool_permissions, &policy.allowed_tools, on)?;
            self.org.update_profile(employee, profile).await?;
            Ok(())
        };
        let changed = self
            .employee_change(
                actor,
                employee,
                action,
                json!({ "change": "ability", "ability": ability, "granted": on }),
                change,
            )
            .await;
        // Also after an error: it only ever narrows to what is stored.
        self.run_rules.take_back(employee).await?;
        changed
    }

    /// Set when `employee` asks a person, or leave it to the company (`None`).
    /// A signed-in person only; authorised and audited. A rule looser than the
    /// company's is refused. A stricter one also counts for work under way.
    pub async fn unasked_set_rule(
        &self,
        actor: &Actor,
        employee: EmployeeId,
        rule: Option<ApprovalPolicy>,
    ) -> CoreResult<()> {
        if actor.human().is_none() {
            return Err(CoreError::PermissionDenied(
                "only a signed-in person can change when an employee asks".into(),
            ));
        }
        let before = self.org.approval_policy_of(employee).await?;
        let company = self.org.get_employee(employee).await?.company_id;
        let company = self.org.get_company(company).await?.policy.approval_policy;
        if rule.is_some_and(|r| r.stricter(company) != r) {
            return Err(CoreError::Conflict(
                "an employee's rule can only be stricter than the company's".into(),
            ));
        }
        let after = rule.unwrap_or(company);
        // Asking less often gives the employee more to do alone.
        let action = if before.stricter(after) == after {
            Action::EmployeeUpdate
        } else {
            Action::EmployeeGrantPermissions
        };
        let change = async {
            let mut profile = self.org.get_employee(employee).await?.profile;
            profile.approval_policy = rule;
            self.org.update_profile(employee, profile).await?;
            Ok(())
        };
        let changed = self
            .employee_change(
                actor,
                employee,
                action,
                json!({ "change": "approval_rule", "before": before, "after": after, "own": rule }),
                change,
            )
            .await;
        // Also after an error: it only ever narrows to what is stored.
        self.run_rules.take_back(employee).await?;
        changed
    }
}
