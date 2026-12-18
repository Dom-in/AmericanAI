//! Company approval and hiring settings, and employees' approval authority.

use super::Ctx;
use crate::error::{CheckResult, parse_json};
use crate::finding::{Finding, Fix, FixAction, Severity, Subject};
use crate::{ids, sql};
use aai_core::{ApprovalPolicy, RiskLevel};
use aai_org::{CompanyPolicy, EmployeeProfile, EmploymentStatus};

pub(crate) async fn run(cx: &Ctx<'_>) -> CheckResult<Vec<Finding>> {
    let mut out = Vec::new();
    companies(cx, &mut out).await?;
    employees(cx, &mut out).await?;
    Ok(out)
}

async fn companies(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let rows: Vec<(String, String, String)> =
        sqlx::query_as(sql::COMPANIES).fetch_all(cx.pool).await?;
    for (id, name, raw) in rows {
        let policy: CompanyPolicy = parse_json("policy of company", &id, &raw)?;
        let subject = || Subject::new("company", id.clone(), Some(name.clone()));
        if policy.approval_policy == ApprovalPolicy::AllowWithinLimits {
            let shell = policy.allows_tool(aai_org::tools::SHELL_RUN);
            let severity = if shell {
                Severity::High
            } else {
                Severity::Warn
            };
            let mut f = Finding::new(
                ids::COMPANY_FULL_ACCESS,
                severity,
                format!("{name} runs actions without asking you"),
            )
            .explain(
                "This company's approval policy lets employees run every action except critical \
                 ones without your approval, including installs, deletes and publishing. Asking \
                 before high-risk actions keeps you in control at little cost.",
            )
            .about(subject())
            .fix(Fix::new(
                "Ask before high-risk actions",
                FixAction::SetCompanyApprovalPolicy {
                    company_id: id.clone(),
                    policy: ApprovalPolicy::AskForHighRisk,
                },
            ));
            if shell {
                f = f.detail("employees of this company may be granted shell commands");
            }
            out.push(f);
        }
        if !policy.recruitment_requires_approval {
            out.push(
                Finding::new(
                    ids::COMPANY_UNAPPROVED_HIRING,
                    Severity::Warn,
                    format!("{name} can hire without your approval"),
                )
                .explain(
                    "Employees of this company can add new AI employees on their own. Each new \
                     employee can spend money and use tools. Require your approval for hires.",
                )
                .about(subject())
                .detail(format!("limit: {} employees", policy.max_employees))
                .fix(Fix::new(
                    "Require my approval for hires",
                    FixAction::RequireRecruitmentApproval {
                        company_id: id.clone(),
                    },
                )),
            );
        }
    }
    Ok(())
}

async fn employees(cx: &Ctx<'_>, out: &mut Vec<Finding>) -> CheckResult<()> {
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(sql::EMPLOYED)
        .bind(EmploymentStatus::Retired.as_str())
        .fetch_all(cx.pool)
        .await?;
    for (id, name, company, raw) in rows {
        let profile: EmployeeProfile = parse_json("profile of employee", &id, &raw)?;
        if profile.decision_authority < RiskLevel::Critical {
            continue;
        }
        out.push(
            Finding::new(
                ids::EMPLOYEE_APPROVES_CRITICAL,
                Severity::Warn,
                format!("{name} may approve critical actions"),
            )
            .explain(
                "This AI employee's decision authority is Critical: it may approve, on the \
                 company's behalf, actions such as permission or credential changes that should \
                 always be decided by a person. High is enough for leaders.",
            )
            .about(Subject::new("employee", id.clone(), Some(name)))
            .detail(format!("company: {company}"))
            .fix(Fix::new(
                "Lower to High",
                FixAction::SetEmployeeDecisionAuthority {
                    employee_id: id,
                    level: RiskLevel::High,
                },
            )),
        );
    }
    Ok(())
}
