//! The approval rule of employees hired before the app kept it.
//!
//! A job says when its employee asks a person ("Always ask"), and the hire
//! dialog shows it. Up to 0.1.2 the hire dropped that rule and only the
//! company's own policy counted. This gives it back: the job is the one the
//! recorded hire or the first note on their models names, or, where there is
//! no record (an imported company), the one whose instructions the employee
//! still carries. When that job is gone, its rule is not guessed: the employee
//! asks before every change, and the owner gets a list to decide from.
//!
//! An employee who has a rule is left alone, so a choice the owner makes
//! later always stands.

use super::jobs_err;
use crate::AppCore;
use crate::company_scope::Readable;
use aai_comms::{NewNotification, NotificationKind, Severity};
use aai_core::id::EmployeeId;
use aai_core::{ApprovalPolicy, CoreError, CoreResult};
use aai_jobs::JobProfile;
use aai_org::Employee;
use aai_security::{Action, Actor, AuditEntry, AuditOutcome, Resource};
use aai_storage::sqlx;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// The recorded reason of every hire from a job ends with this and the title.
const HIRED_FROM: &str = "Hire from the job profile \"";

/// And the note on the first models of such a hire starts with this.
const HIRED_AS: &str = "hired as ";
const NOT_RATED: &str = ", on a model that is not rated yet";
/// Employees the owner has to decide about, with the title of their job.
const SETTING_UNCLEAR: &str = "job_rules.unclear";

/// An employee whose job is gone, for the owner's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnclearRule {
    pub employee_id: EmployeeId,
    pub employee_name: String,
    pub company_name: String,
    /// The job they were hired for, by its title then.
    pub job: String,
    /// What the company's own policy says, if they follow that.
    pub company_approval_policy: ApprovalPolicy,
}

/// What was given back at this start.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct KeptRules {
    /// Names of employees who now ask more often, as their job promised.
    pub restored: Vec<String>,
    /// Names of employees whose job is gone. Its rule is not known, so they
    /// ask before every change until the owner decides.
    pub job_gone: Vec<String>,
}

impl AppCore {
    /// Give employees hired from a job its approval rule if they have none.
    /// Runs at every start, before any work resumes, and after an import.
    pub async fn keep_job_rules(&self) -> CoreResult<KeptRules> {
        let mut without = Vec::new();
        for c in self.org.list_companies().await? {
            for e in self.org.list_employees(c.id, true).await? {
                if e.profile.approval_policy.is_none() {
                    without.push((c.policy.approval_policy, e));
                }
            }
        }
        let mut out = KeptRules::default();
        if without.is_empty() {
            return Ok(out);
        }
        let hired_as = self.recorded_jobs().await?;
        let jobs = self.jobs.list().await.map_err(jobs_err)?;
        for (company, e) in without {
            let (rule, known) = match hired_as.get(&e.id.to_string()) {
                Some(title) => match jobs.iter().find(|j| j.spec.title == *title) {
                    Some(job) => (job.spec.approval_policy, true),
                    None => {
                        // First the list, so nobody is left out of it.
                        let mut unclear = self.unclear().await?;
                        unclear.insert(e.id.to_string(), title.clone());
                        self.db.settings().set(SETTING_UNCLEAR, &unclear).await?;
                        (ApprovalPolicy::AlwaysAsk, false)
                    }
                },
                None => match jobs.iter().find(|j| carries(&e, j)) {
                    Some(job) => (job.spec.approval_policy, true),
                    None => continue,
                },
            };
            self.org.keep_approval_policy(e.id, rule).await?;
            if company.stricter(rule) == company || !e.is_employed() {
                continue;
            }
            let resource = Resource::Employee {
                company: e.company_id,
                employee: Some(e.id),
            };
            let entry = AuditEntry::new(
                &Actor::System,
                Action::EmployeeUpdate,
                &resource,
                AuditOutcome::Allowed,
            )
            .with_reason("the approval rule of the job this employee was hired for counts again")
            .with_details(json!({ "approval_policy": rule, "job_found": known }));
            self.security
                .audit()
                .record(entry)
                .await
                .map_err(CoreError::from)?;
            if known {
                out.restored.push(e.name);
            } else {
                out.job_gone.push(e.name);
            }
        }
        self.tell_kept_rules(&out).await;
        Ok(out)
    }

    /// The employees whose rule the owner has to decide, for whom the person
    /// may see. Setting a rule (`admin_update_employee`) takes them off it.
    pub async fn job_rules_unclear(&self, actor: &Actor) -> CoreResult<Vec<UnclearRule>> {
        let unclear = self.unclear().await?;
        let mut out = Vec::new();
        if unclear.is_empty() {
            return Ok(out);
        }
        for c in self.org.list_companies().await? {
            if self.reading(actor, Readable::Company(c.id)).await.is_err() {
                continue;
            }
            for e in self.org.list_employees(c.id, false).await? {
                if let Some(job) = unclear.get(&e.id.to_string()) {
                    out.push(UnclearRule {
                        employee_id: e.id,
                        employee_name: e.name,
                        company_name: c.name.clone(),
                        job: job.clone(),
                        company_approval_policy: c.policy.approval_policy,
                    });
                }
            }
        }
        Ok(out)
    }

    pub(crate) async fn job_rule_decided(&self, employee: EmployeeId) -> CoreResult<()> {
        let mut unclear = self.unclear().await?;
        if unclear.remove(&employee.to_string()).is_some() {
            self.db.settings().set(SETTING_UNCLEAR, &unclear).await?;
        }
        Ok(())
    }

    async fn unclear(&self) -> CoreResult<BTreeMap<String, String>> {
        Ok(self
            .db
            .settings()
            .get(SETTING_UNCLEAR)
            .await?
            .unwrap_or_default())
    }

    /// Job title by employee, from the recorded hires and the first note on
    /// their models.
    async fn recorded_jobs(&self) -> CoreResult<HashMap<String, String>> {
        let storage = |e: sqlx::Error| CoreError::Storage(e.to_string());
        let notes: Vec<(String, String)> = sqlx::query_as(
            "SELECT employee_id, note FROM staffing_chains WHERE note LIKE 'hired as %' \
             ORDER BY version DESC",
        )
        .fetch_all(self.db.pool())
        .await
        .map_err(storage)?;
        let mut jobs: HashMap<String, String> = notes
            .into_iter()
            .filter_map(|(id, note)| {
                let title = note.strip_prefix(HIRED_AS)?;
                Some((
                    id,
                    title.strip_suffix(NOT_RATED).unwrap_or(title).to_string(),
                ))
            })
            .collect();
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT payload FROM events WHERE kind = 'employee_hired'")
                .fetch_all(self.db.pool())
                .await
                .map_err(storage)?;
        jobs.extend(rows.iter().filter_map(|raw| {
            let p: Value = serde_json::from_str(raw).ok()?;
            let id = p["employee_id"].as_str()?.to_string();
            Some((id, job_title(p["recruitment"]["justification"].as_str()?)?))
        }));
        Ok(jobs)
    }

    async fn tell_kept_rules(&self, kept: &KeptRules) {
        let told = [
            (
                NotificationKind::SystemNotice,
                &kept.restored,
                "Employees ask you first, as their job says",
                "An earlier version did not keep to it. Now they do",
            ),
            (
                // Leads to the list on the Approvals page.
                NotificationKind::ApprovalNeeded,
                &kept.job_gone,
                "Decide when these employees ask you",
                "The job they were hired for is gone, so its rule is not known. Until you decide, they ask before every change",
            ),
        ];
        for (kind, names, title, body) in told {
            if names.is_empty() {
                continue;
            }
            let note = NewNotification::new(kind, Severity::Info, title)
                .body(format!("{body}: {}", names.join(", ")));
            if let Err(e) = self.notifications.notify(note).await {
                tracing::error!(error = %e, "could not tell the owner about restored approval rules");
            }
        }
    }
}

fn job_title(justification: &str) -> Option<String> {
    let (_, rest) = justification.rsplit_once(HIRED_FROM)?;
    Some(rest.strip_suffix("\".")?.to_string())
}

/// Whether the employee still has the opening of the job's instructions
/// (see `aai_jobs::hire::employee_instructions`).
fn carries(e: &Employee, job: &JobProfile) -> bool {
    let (title, summary) = (&job.spec.title, &job.spec.summary);
    e.description
        .starts_with(&format!("You are the company's {title}. {summary}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_job_is_read_from_both_forms_of_the_recorded_reason() {
        for reason in [
            "Hire from the job profile \"DevOps Engineer\".",
            "We deploy too rarely. Hire from the job profile \"DevOps Engineer\".",
        ] {
            assert_eq!(job_title(reason).as_deref(), Some("DevOps Engineer"));
        }
        assert_eq!(job_title("More hands"), None);
    }
}
