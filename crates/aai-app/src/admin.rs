//! Changes to companies, employees and provider accounts made by a person.
//!
//! Every change here is authorised and audited before it is applied
//! (authorise, then audit, then act), with the acting user from their
//! session. A change to a company's policy (approval policy, allowed tools,
//! limits) is `policy.change` with the policy before and after on record;
//! hiring with extra permissions also needs `employee.grant_permissions`;
//! other organisation changes are `company.*` / `employee.*`; provider
//! accounts are `account.manage`. When the change then fails, that is
//! recorded too.

mod chatgpt;
mod comeback;
pub use chatgpt::ChatGptSignInDone;
pub use comeback::EmployeeComeback;

use crate::AppCore;
use aai_core::id::{AccountId, CompanyId, DepartmentId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_gateway::{AccountPatch, NewAccount, ProviderAccount};
use aai_org::{
    Company, CompanyPatch, CompanyPolicy, Department, Employee, EmployeePatch, EmployeeProfile,
    EmploymentStatus, InstantiatedCompany, NewCompany, NewDepartment, NewEmployee, TemplateOptions,
};
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use serde_json::{Value, json};

/// A policy as it compares for "did it change": the tool list normalised the
/// way the organisation stores it.
fn normalized(policy: &CompanyPolicy) -> CompanyPolicy {
    let mut p = policy.clone();
    p.allowed_tools = aai_org::tools::normalize(p.allowed_tools);
    p
}

impl AppCore {
    /// Run `apply` after every one of `checks` was authorised and recorded;
    /// record a failure of `apply` against the first check.
    pub(crate) async fn audited<T, F>(
        &self,
        actor: &Actor,
        checks: &[(Action, Resource, Value)],
        apply: F,
    ) -> CoreResult<T>
    where
        F: Future<Output = CoreResult<T>>,
    {
        // Every check passes before anything is recorded as allowed: a
        // refused part refuses (and records) the whole change.
        for (action, resource, _) in checks {
            self.security.require(actor, *action, resource).await?;
        }
        for (action, resource, details) in checks {
            self.security
                .audit()
                .record(
                    AuditEntry::new(actor, *action, resource, AuditOutcome::Allowed)
                        .with_details(details.clone()),
                )
                .await?;
        }
        let r = apply.await;
        if let (Err(e), Some((action, resource, details))) = (&r, checks.first()) {
            let entry = AuditEntry::new(actor, *action, resource, AuditOutcome::Failed)
                .with_reason(e.to_string())
                .with_details(details.clone());
            if let Err(audit) = self.security.audit().record(entry).await {
                tracing::error!(error = %audit, "could not record that a change was not applied");
            }
        }
        r
    }

    fn employee_resource(company: CompanyId, employee: Option<EmployeeId>) -> Resource {
        Resource::Employee { company, employee }
    }

    pub(crate) async fn employee_change<T, F>(
        &self,
        actor: &Actor,
        id: EmployeeId,
        action: Action,
        details: Value,
        apply: F,
    ) -> CoreResult<T>
    where
        F: Future<Output = CoreResult<T>>,
    {
        let company = self.org.get_employee(id).await?.company_id;
        let resource = Self::employee_resource(company, Some(id));
        let changed = self
            .audited(actor, &[(action, resource, details)], apply)
            .await?;
        // A suspended or retired employee may no longer use the agent apps;
        // the gate reads that only when an app starts.
        self.stop_ext_work_no_longer_allowed(company).await;
        Ok(changed)
    }

    // ---- companies --------------------------------------------------------

    /// Create a company. A policy other than the default is a policy change.
    pub async fn admin_create_company(
        &self,
        actor: &Actor,
        new: NewCompany,
    ) -> CoreResult<Company> {
        let mut checks = vec![(
            Action::CompanyCreate,
            Resource::App,
            json!({ "name": new.name }),
        )];
        let default = CompanyPolicy::default();
        if normalized(&new.policy) != normalized(&default) {
            checks.push((
                Action::PolicyChange,
                Resource::Policy,
                json!({ "change": "company_policy", "before": default, "after": new.policy }),
            ));
        }
        self.audited(actor, &checks, async {
            Ok(self.org.create_company(new).await?)
        })
        .await
    }

    pub async fn admin_create_company_from_template(
        &self,
        actor: &Actor,
        template_id: &str,
        options: TemplateOptions,
    ) -> CoreResult<InstantiatedCompany> {
        let mut checks = vec![(
            Action::CompanyCreate,
            Resource::App,
            json!({ "template": template_id }),
        )];
        let default = CompanyPolicy::default();
        if let Some(policy) = &options.policy
            && normalized(policy) != normalized(&default)
        {
            checks.push((
                Action::PolicyChange,
                Resource::Policy,
                json!({ "change": "company_policy", "before": default, "after": policy }),
            ));
        }
        self.audited(actor, &checks, async {
            Ok(self
                .org
                .create_company_from_template(template_id, options)
                .await?)
        })
        .await
    }

    /// Update a company. Changing its policy needs `policy.change` (owner,
    /// recent sign-in when a password is set) and records the policy before
    /// and after; other fields are `company.update`.
    pub async fn admin_update_company(
        &self,
        actor: &Actor,
        id: CompanyId,
        patch: CompanyPatch,
    ) -> CoreResult<Company> {
        let current = self.org.get_company(id).await?;
        let mut fields: Vec<&str> = Vec::new();
        if patch.name.is_some() {
            fields.push("name");
        }
        if patch.description.is_some() {
            fields.push("description");
        }
        if patch.mission.is_some() {
            fields.push("mission");
        }
        let mut checks = Vec::new();
        if let Some(budget) = patch.monthly_budget_usd {
            fields.push("monthly_budget_usd");
            checks.push((
                Action::CompanyUpdate,
                Resource::Company(id),
                json!({
                    "fields": fields,
                    "monthly_budget_usd": { "before": current.monthly_budget_usd, "after": budget },
                }),
            ));
        } else if !fields.is_empty() {
            checks.push((
                Action::CompanyUpdate,
                Resource::Company(id),
                json!({ "fields": fields }),
            ));
        }
        if let Some(policy) = &patch.policy
            && normalized(policy) != normalized(&current.policy)
        {
            checks.push((
                Action::PolicyChange,
                Resource::Policy,
                json!({
                    "change": "company_policy",
                    "company_id": id,
                    "before": current.policy,
                    "after": policy,
                }),
            ));
        }
        if checks.is_empty() {
            // Nothing that changes anything: still only for someone who may update it.
            self.security
                .require(actor, Action::CompanyUpdate, &Resource::Company(id))
                .await?;
            return Ok(self.org.update_company(id, patch).await?);
        }
        // The policy change first: a failure is recorded against it.
        checks.reverse();
        let narrows = patch.policy.is_some();
        let company = self
            .audited(actor, &checks, async {
                Ok(self.org.update_company(id, patch).await?)
            })
            .await?;
        if narrows {
            // The gate reads the company's allowed tools only when an app starts.
            self.stop_ext_work_no_longer_allowed(id).await;
        }
        Ok(company)
    }

    pub async fn admin_create_department(
        &self,
        actor: &Actor,
        department: NewDepartment,
    ) -> CoreResult<Department> {
        let checks = [(
            Action::CompanyUpdate,
            Resource::Company(department.company_id),
            json!({ "department": "create", "name": department.name }),
        )];
        self.audited(actor, &checks, async {
            Ok(self.org.create_department(department).await?)
        })
        .await
    }

    // ---- employees --------------------------------------------------------

    /// Hire an employee. Tool permissions or a decision authority above the
    /// default are a permission grant as well.
    pub async fn admin_hire_employee(
        &self,
        actor: &Actor,
        employee: NewEmployee,
    ) -> CoreResult<Employee> {
        let company = employee.company_id;
        let mut checks = vec![(
            Action::EmployeeHire,
            Self::employee_resource(company, None),
            json!({ "name": employee.name, "title": employee.title }),
        )];
        let default = EmployeeProfile::default();
        if !employee.profile.tool_permissions.is_empty()
            || employee.profile.decision_authority > default.decision_authority
        {
            checks.push((
                Action::EmployeeGrantPermissions,
                Self::employee_resource(company, None),
                json!({
                    "change": "permissions",
                    "before": Value::Null,
                    "after": {
                        "tool_permissions": employee.profile.tool_permissions,
                        "decision_authority": employee.profile.decision_authority,
                    },
                }),
            ));
        }
        let hired = self
            .audited(actor, &checks, async {
                Ok(self.org.hire_employee(employee).await?)
            })
            .await?;
        crate::ext_agents::confirm_if_owner(
            &self.db,
            actor,
            hired.id,
            &hired.profile.tool_permissions,
        )
        .await;
        Ok(hired)
    }

    pub async fn admin_update_employee(
        &self,
        actor: &Actor,
        id: EmployeeId,
        patch: EmployeePatch,
    ) -> CoreResult<Employee> {
        let fields: Vec<&str> = [
            patch.name.as_ref().map(|_| "name"),
            patch.title.as_ref().map(|_| "title"),
            patch.description.as_ref().map(|_| "description"),
            patch.approval_policy.as_ref().map(|_| "approval_policy"),
        ]
        .into_iter()
        .flatten()
        .collect();
        // When an employee has to ask is a permission.
        let rule = patch.approval_policy;
        let action = match rule {
            Some(_) => Action::EmployeeGrantPermissions,
            None => Action::EmployeeUpdate,
        };
        let changed = self
            .employee_change(
                actor,
                id,
                action,
                json!({ "fields": fields, "approval_policy": rule }),
                async {
                    let e = self.org.update_employee(id, patch).await?;
                    if rule.is_some() {
                        self.job_rule_decided(id).await?;
                    }
                    Ok(e)
                },
            )
            .await;
        if rule.is_some() {
            // A stricter rule also counts for work under way. Also after an
            // error: it only ever narrows to what is stored.
            self.run_rules.take_back(id).await?;
        }
        changed
    }

    /// Change an employee's status; retiring is `employee.retire`.
    pub async fn admin_set_employee_status(
        &self,
        actor: &Actor,
        id: EmployeeId,
        status: EmploymentStatus,
    ) -> CoreResult<Employee> {
        let action = if status == EmploymentStatus::Retired {
            Action::EmployeeRetire
        } else {
            Action::EmployeeUpdate
        };
        self.employee_change(actor, id, action, json!({ "status": status }), async {
            Ok(self.org.change_status(id, status).await?)
        })
        .await
    }

    pub async fn admin_reinstate_employee(
        &self,
        actor: &Actor,
        id: EmployeeId,
    ) -> CoreResult<Employee> {
        self.employee_change(
            actor,
            id,
            Action::EmployeeUpdate,
            json!({ "status": "reinstated" }),
            async { Ok(self.org.reinstate_employee(id).await?) },
        )
        .await
    }

    pub async fn admin_retire_employee(
        &self,
        actor: &Actor,
        id: EmployeeId,
    ) -> CoreResult<Employee> {
        self.employee_change(
            actor,
            id,
            Action::EmployeeRetire,
            json!({ "status": EmploymentStatus::Retired }),
            async { Ok(self.org.retire_employee(id).await?) },
        )
        .await
    }

    pub async fn admin_change_manager(
        &self,
        actor: &Actor,
        id: EmployeeId,
        manager_id: Option<EmployeeId>,
    ) -> CoreResult<Employee> {
        self.employee_change(
            actor,
            id,
            Action::EmployeeUpdate,
            json!({ "manager_id": manager_id }),
            async { Ok(self.org.change_manager(id, manager_id).await?) },
        )
        .await
    }

    pub async fn admin_move_department(
        &self,
        actor: &Actor,
        id: EmployeeId,
        department_id: Option<DepartmentId>,
    ) -> CoreResult<Employee> {
        self.employee_change(
            actor,
            id,
            Action::EmployeeUpdate,
            json!({ "department_id": department_id }),
            async { Ok(self.org.move_department(id, department_id).await?) },
        )
        .await
    }

    // ---- provider accounts -------------------------------------------------

    /// Connect a provider account. The key goes to the credential store and
    /// never into the audit trail.
    pub async fn admin_add_account(
        &self,
        actor: &Actor,
        account: NewAccount,
    ) -> CoreResult<ProviderAccount> {
        let checks = [(
            Action::AccountManage,
            Resource::Account(None),
            json!({
                "change": "add",
                "provider": account.provider,
                "display_name": account.display_name,
                "base_url": account.base_url,
                "has_key": account.api_key.as_deref().is_some_and(|k| !k.trim().is_empty()),
            }),
        )];
        self.audited(actor, &checks, async {
            Ok(self.gateway.add_account(account).await?)
        })
        .await
    }

    /// Change a provider account. Records which fields changed and the
    /// server address before and after; never the key.
    pub async fn admin_update_account(
        &self,
        actor: &Actor,
        id: AccountId,
        patch: AccountPatch,
    ) -> CoreResult<ProviderAccount> {
        let current = self.gateway.account(id).await?;
        let fields: Vec<&str> = [
            patch.display_name.as_ref().map(|_| "display_name"),
            patch.base_url.as_ref().map(|_| "base_url"),
            patch.api_key.as_ref().map(|_| "api_key"),
            patch.account_group.as_ref().map(|_| "account_group"),
            patch.priority.as_ref().map(|_| "priority"),
            patch.enabled.as_ref().map(|_| "enabled"),
            patch
                .monthly_limit_usd
                .as_ref()
                .map(|_| "monthly_limit_usd"),
            patch.default_model.as_ref().map(|_| "default_model"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut details = json!({ "change": "update", "fields": fields });
        if let Some(url) = &patch.base_url {
            details["base_url"] = json!({ "before": current.base_url, "after": url });
        }
        let checks = [(Action::AccountManage, Resource::Account(Some(id)), details)];
        let reconnected = patch.api_key.as_ref().is_some_and(|k| !k.trim().is_empty())
            || patch
                .base_url
                .as_ref()
                .is_some_and(|url| *url != current.base_url);
        self.audited(actor, &checks, async {
            let account = self.gateway.update_account(id, patch).await?;
            if reconnected {
                // The router's block was about the old key or address.
                self.router.retry_account(id).await?;
            }
            Ok(account)
        })
        .await
    }

    pub async fn admin_remove_account(&self, actor: &Actor, id: AccountId) -> CoreResult<()> {
        let current = self.gateway.account(id).await?;
        let checks = [(
            Action::AccountManage,
            Resource::Account(Some(id)),
            json!({ "change": "remove", "display_name": current.display_name }),
        )];
        self.audited(actor, &checks, async {
            Ok(self.gateway.remove_account(id).await?)
        })
        .await
    }

    pub async fn admin_reset_account_health(&self, actor: &Actor, id: AccountId) -> CoreResult<()> {
        let checks = [(
            Action::AccountManage,
            Resource::Account(Some(id)),
            json!({ "change": "reset_health" }),
        )];
        self.audited(actor, &checks, async {
            self.gateway.reset_health(id).await?;
            // The router keeps its own breakers per account and model; without
            // this the account would still be skipped after the reset.
            self.router
                .clear_account_breakers(id)
                .await
                .map_err(CoreError::from)
        })
        .await
    }
}
