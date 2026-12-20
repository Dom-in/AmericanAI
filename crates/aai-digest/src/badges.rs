//! Badge counts for navigation: waiting-on-you per company and employee,
//! and unread counts. Each source is counted over a capped subquery; a
//! source that reaches its cap marks its total, and the whole result, as
//! capped.

use crate::error::DigestResult;
use crate::model::{Badges, CompanyBadge, Count, EmployeeBadge, Named};
use crate::rows::{capped, count, named, opt_text};
use crate::{BadgeOptions, DigestReader, sql};
use aai_storage::sqlx;
use std::collections::BTreeMap;

/// One grouped row: who it is about and how many.
struct Group {
    company: Option<Named>,
    employee: Option<Named>,
    employee_company: Option<String>,
    n: u64,
}

#[derive(Default)]
struct CompanyTally {
    name: Option<String>,
    waiting: u64,
    unread: u64,
}

#[derive(Default)]
struct EmployeeTally {
    name: Option<String>,
    company_id: Option<String>,
    waiting: u64,
}

impl DigestReader {
    /// Badge counts for `owner` (a comms participant key, normally
    /// [`crate::OWNER`]).
    pub async fn badges(&self, owner: &str, opts: &BadgeOptions) -> DigestResult<Badges> {
        let mut waiting = Vec::new();
        let mut waiting_total = Count::default();
        for statement in [
            sql::BADGE_APPROVALS,
            sql::BADGE_AUTOMATIONS,
            sql::BADGE_QUESTIONS,
            sql::BADGE_REVIEWS,
            sql::BADGE_PLANS,
            sql::BADGE_PROPOSALS,
        ] {
            let groups = self.groups(statement, None, opts.cap).await?;
            waiting_total.add(total(&groups, opts.cap));
            waiting.extend(groups);
        }
        let inbox = self.groups(sql::BADGE_INBOX, Some(owner), opts.cap).await?;
        let unhandled_inbox = total(&inbox, opts.cap);
        waiting_total.add(unhandled_inbox);
        waiting.extend(inbox);

        let notes = self
            .groups(sql::BADGE_NOTIFICATIONS, None, opts.cap)
            .await?;
        let unread_notifications = total(&notes, opts.cap);

        let mut companies: BTreeMap<Option<String>, CompanyTally> = BTreeMap::new();
        let mut employees: BTreeMap<String, EmployeeTally> = BTreeMap::new();
        for g in &waiting {
            let c = company_entry(&mut companies, &g.company);
            c.waiting += g.n;
            if let Some(e) = &g.employee {
                let t = employees.entry(e.id.clone()).or_default();
                t.name = t.name.take().or_else(|| e.name.clone());
                t.company_id = t.company_id.take().or_else(|| g.employee_company.clone());
                t.waiting += g.n;
            }
        }
        for g in &notes {
            company_entry(&mut companies, &g.company).unread += g.n;
        }

        let mut by_company: Vec<CompanyBadge> = companies
            .into_iter()
            .map(|(id, t)| CompanyBadge {
                company: id.map(|id| Named { id, name: t.name }),
                waiting_on_you: t.waiting,
                unread_notifications: t.unread,
            })
            .collect();
        by_company.sort_by(|a, b| {
            b.waiting_on_you
                .cmp(&a.waiting_on_you)
                .then(b.unread_notifications.cmp(&a.unread_notifications))
                .then_with(|| {
                    a.company
                        .as_ref()
                        .map(|c| &c.id)
                        .cmp(&b.company.as_ref().map(|c| &c.id))
                })
        });
        let mut by_employee: Vec<EmployeeBadge> = employees
            .into_iter()
            .map(|(id, t)| EmployeeBadge {
                employee: Named { id, name: t.name },
                company_id: t.company_id,
                waiting_on_you: t.waiting,
            })
            .collect();
        by_employee.sort_by(|a, b| {
            b.waiting_on_you
                .cmp(&a.waiting_on_you)
                .then_with(|| a.employee.id.cmp(&b.employee.id))
        });

        Ok(Badges {
            capped: waiting_total.capped || unread_notifications.capped,
            waiting_on_you: waiting_total,
            unread_notifications,
            unhandled_inbox,
            by_company,
            by_employee,
        })
    }

    /// Total waiting on the owner, as in [`Badges::waiting_on_you`].
    pub async fn waiting_on_you(&self, owner: &str, opts: &BadgeOptions) -> DigestResult<Count> {
        Ok(self.badges(owner, opts).await?.waiting_on_you)
    }

    async fn groups(
        &self,
        statement: &'static str,
        recipient: Option<&str>,
        cap: u32,
    ) -> DigestResult<Vec<Group>> {
        let mut q = sqlx::query(statement);
        if let Some(r) = recipient {
            q = q.bind(r.to_string());
        }
        let rows = q.bind(i64::from(cap)).fetch_all(self.pool()).await?;
        rows.iter()
            .map(|row| {
                Ok(Group {
                    company: named(row, "company_id", "company_name")?,
                    employee: named(row, "employee_id", "employee_name")?,
                    employee_company: opt_text(row, "employee_company_id")?,
                    n: count(row, "n")?,
                })
            })
            .collect()
    }
}

fn total(groups: &[Group], cap: u32) -> Count {
    capped(groups.iter().map(|g| g.n).sum(), cap)
}

fn company_entry<'a>(
    map: &'a mut BTreeMap<Option<String>, CompanyTally>,
    company: &Option<Named>,
) -> &'a mut CompanyTally {
    let entry = map
        .entry(company.as_ref().map(|c| c.id.clone()))
        .or_default();
    if entry.name.is_none() {
        entry.name = company.as_ref().and_then(|c| c.name.clone());
    }
    entry
}
