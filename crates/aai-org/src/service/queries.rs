//! Read-only views: employees, hierarchy and statistics.

use super::{OrgService, load_context, load_context_of_employee};
use crate::error::{OrgError, OrgResult};
use crate::hierarchy::{CompanyStats, OrgChart, build_org_chart, compute_stats};
use crate::model::{Employee, EmployeeSummary};
use crate::repo::EmployeeRepo;
use aai_core::ApprovalPolicy;
use aai_core::id::{CompanyId, EmployeeId};

impl OrgService {
    pub async fn get_employee(&self, id: EmployeeId) -> OrgResult<Employee> {
        let mut conn = self.conn().await?;
        EmployeeRepo::get(&mut conn, id)
            .await?
            .ok_or(OrgError::EmployeeNotFound(id))
    }

    /// Employees of a company in hiring order. Retired employees are included
    /// only when `include_retired` is set.
    pub async fn list_employees(
        &self,
        company: CompanyId,
        include_retired: bool,
    ) -> OrgResult<Vec<Employee>> {
        let mut conn = self.conn().await?;
        let ctx = load_context(&mut conn, company).await?;
        Ok(ctx
            .roster
            .all()
            .iter()
            .filter(|e| include_retired || e.is_employed())
            .cloned()
            .collect())
    }

    /// The reporting tree of a company (retired employees excluded).
    pub async fn org_chart(&self, company: CompanyId) -> OrgResult<OrgChart> {
        let mut conn = self.conn().await?;
        let ctx = load_context(&mut conn, company).await?;
        build_org_chart(&ctx.company, &ctx.departments, &ctx.roster)
    }

    /// The managers above an employee, nearest first, ending at the top.
    pub async fn chain_of_command(&self, employee: EmployeeId) -> OrgResult<Vec<EmployeeSummary>> {
        let mut conn = self.conn().await?;
        let (ctx, _) = load_context_of_employee(&mut conn, employee).await?;
        Ok(ctx
            .roster
            .chain_of_command(employee)
            .into_iter()
            .map(|e| EmployeeSummary::of(e, ctx.department_name(e.department_id)))
            .collect())
    }

    /// Non-retired employees reporting directly to `employee`.
    pub async fn direct_reports(&self, employee: EmployeeId) -> OrgResult<Vec<Employee>> {
        let mut conn = self.conn().await?;
        let (ctx, _) = load_context_of_employee(&mut conn, employee).await?;
        Ok(ctx
            .roster
            .direct_reports(employee)
            .into_iter()
            .cloned()
            .collect())
    }

    /// Every non-retired employee below `employee`, at any depth (breadth-first).
    pub async fn span(&self, employee: EmployeeId) -> OrgResult<Vec<Employee>> {
        let mut conn = self.conn().await?;
        let (ctx, _) = load_context_of_employee(&mut conn, employee).await?;
        Ok(ctx.roster.span(employee).into_iter().cloned().collect())
    }

    /// Headcount and breakdowns by status, role and department.
    pub async fn company_stats(&self, company: CompanyId) -> OrgResult<CompanyStats> {
        let mut conn = self.conn().await?;
        let ctx = load_context(&mut conn, company).await?;
        Ok(compute_stats(&ctx.company, &ctx.departments, &ctx.roster))
    }

    /// When this employee asks a person right now: the company's policy, or the
    /// employee's own if that is stricter.
    pub async fn approval_policy_of(&self, employee: EmployeeId) -> OrgResult<ApprovalPolicy> {
        let mut conn = self.conn().await?;
        let (ctx, e) = load_context_of_employee(&mut conn, employee).await?;
        let company = ctx.company.policy.approval_policy;
        Ok(e.profile
            .approval_policy
            .map_or(company, |own| company.stricter(own)))
    }

    /// The tools an employee may actually use right now: their own permissions
    /// limited by the company's current `allowed_tools`. A retired or suspended
    /// employee has none.
    pub async fn effective_tools(&self, employee: EmployeeId) -> OrgResult<Vec<String>> {
        let mut conn = self.conn().await?;
        let (ctx, e) = load_context_of_employee(&mut conn, employee).await?;
        if !e.is_employed() || e.status == crate::model::EmploymentStatus::Suspended {
            return Ok(Vec::new());
        }
        Ok(e.profile
            .tool_permissions
            .iter()
            .filter(|t| ctx.company.policy.allows_tool(t))
            .cloned()
            .collect())
    }
}
