//! The owner's day: tasks completed, started and blocked, reviews decided,
//! failures, and spend, from recorded rows only.

use crate::error::DigestResult;
use crate::model::{
    CompanySpend, Failure, FailureSource, LinkTarget, ReviewDecision, ReviewVerdict, Screen,
    Section, TaskRef, TodayDigest,
};
use crate::rows::{capped, named, opt_text, text, time};
use crate::{DigestReader, TodayOptions, day_window, spend, sql};
use aai_storage::sqlx::{self, sqlite::SqliteRow};
use chrono::NaiveDate;
use std::collections::HashSet;

impl DigestReader {
    /// The digest of `date`, cut at `utc_offset_minutes` east of UTC (the
    /// owner's offset on that day). `owner` is the comms participant key
    /// used for the "needs you" count, normally [`crate::OWNER`].
    pub async fn today(
        &self,
        owner: &str,
        date: NaiveDate,
        utc_offset_minutes: i32,
        opts: &TodayOptions,
    ) -> DigestResult<TodayDigest> {
        let (start, end) = day_window(date, utc_offset_minutes)?;
        let (from, to) = (aai_storage::ts(start), aai_storage::ts(end));
        let cap = i64::from(opts.cap);
        let pool = self.pool();

        let rows = sqlx::query(sql::TODAY_COMPLETED)
            .bind(&from)
            .bind(&to)
            .bind(cap)
            .fetch_all(pool)
            .await?;
        let completed = section(&rows, opts, task_ref)?;

        let started = self.entered("in_progress", &from, &to, opts).await?;
        let blocked = self.entered("blocked", &from, &to, opts).await?;

        let rows = sqlx::query(sql::TODAY_REVIEWS)
            .bind(&from)
            .bind(&to)
            .bind(cap)
            .fetch_all(pool)
            .await?;
        let reviews_decided = section(&rows, opts, review)?;

        let failures = self.failures(&from, &to, opts).await?;

        let spend_cap = i64::from(opts.spend_cap);
        let row = sqlx::query(sql::TODAY_SPEND)
            .bind(&from)
            .bind(&to)
            .bind(spend_cap)
            .fetch_one(pool)
            .await?;
        let spend = spend::from_row(&row, Some(opts.spend_cap))?;
        let rows = sqlx::query(sql::TODAY_SPEND_BY_COMPANY)
            .bind(&from)
            .bind(&to)
            .bind(spend_cap)
            .fetch_all(pool)
            .await?;
        let spend_by_company = rows
            .iter()
            .map(|r| {
                Ok(CompanySpend {
                    company: named(r, "company_id", "company_name")?,
                    spend: spend::from_row(r, None)?,
                })
            })
            .collect::<DigestResult<Vec<_>>>()?;

        let needs_you = self.waiting_on_you(owner, &opts.badges).await?;

        Ok(TodayDigest {
            date,
            utc_offset_minutes,
            start,
            end,
            needs_you,
            completed,
            started,
            blocked,
            reviews_decided,
            failures,
            spend,
            spend_by_company,
        })
    }

    /// Tasks that moved into `status` within the day, each task once (its
    /// latest move), newest first.
    async fn entered(
        &self,
        status: &str,
        from: &str,
        to: &str,
        opts: &TodayOptions,
    ) -> DigestResult<Section<TaskRef>> {
        let rows = self.history(status, from, to, opts).await?;
        let mut seen = HashSet::new();
        let mut unique = Vec::new();
        for row in &rows {
            if seen.insert(text(row, "task_id")?) {
                unique.push(task_ref(row)?);
            }
        }
        // The cap applies to rows read, not to distinct tasks.
        let count = crate::Count {
            count: unique.len() as u64,
            capped: rows.len() as u64 >= u64::from(opts.cap),
        };
        unique.truncate(opts.list_limit);
        Ok(Section {
            count,
            items: unique,
        })
    }

    async fn history(
        &self,
        status: &str,
        from: &str,
        to: &str,
        opts: &TodayOptions,
    ) -> DigestResult<Vec<SqliteRow>> {
        Ok(sqlx::query(sql::TODAY_ENTERED)
            .bind(status)
            .bind(from)
            .bind(to)
            .bind(i64::from(opts.cap))
            .fetch_all(self.pool())
            .await?)
    }

    /// Tasks that failed and runs that finished failed, newest first.
    async fn failures(
        &self,
        from: &str,
        to: &str,
        opts: &TodayOptions,
    ) -> DigestResult<Section<Failure>> {
        let task_rows = self.history("failed", from, to, opts).await?;
        let run_rows = sqlx::query(sql::TODAY_RUN_FAILURES)
            .bind(from)
            .bind(to)
            .bind(i64::from(opts.cap))
            .fetch_all(self.pool())
            .await?;
        let mut items = Vec::with_capacity(task_rows.len() + run_rows.len());
        for row in &task_rows {
            let task = task_ref(row)?;
            let reason = opt_text(row, "reason")?.filter(|r| !r.trim().is_empty());
            let category = opt_text(row, "failure_category")?;
            items.push(Failure {
                source: FailureSource::Task,
                title: task
                    .title
                    .clone()
                    .unwrap_or_else(|| "A deleted task".into()),
                detail: reason.or(category),
                company: task.company,
                employee: task.employee,
                at: task.at,
                link: task.link,
            });
        }
        for row in &run_rows {
            let id = text(row, "id")?;
            items.push(Failure {
                source: FailureSource::Run,
                title: opt_text(row, "title")?.unwrap_or_default(),
                detail: opt_text(row, "detail")?,
                company: named(row, "company_id", "company_name")?,
                employee: named(row, "employee_id", "employee_name")?,
                at: time(row, "since")?,
                link: LinkTarget::new(Screen::Run, id),
            });
        }
        items.sort_by_key(|f| std::cmp::Reverse(f.at));
        let mut count = capped(task_rows.len() as u64, opts.cap);
        count.add(capped(run_rows.len() as u64, opts.cap));
        items.truncate(opts.list_limit);
        Ok(Section { count, items })
    }
}

fn section<T>(
    rows: &[SqliteRow],
    opts: &TodayOptions,
    map: fn(&SqliteRow) -> DigestResult<T>,
) -> DigestResult<Section<T>> {
    let items = rows
        .iter()
        .take(opts.list_limit)
        .map(map)
        .collect::<DigestResult<Vec<_>>>()?;
    Ok(Section {
        count: capped(rows.len() as u64, opts.cap),
        items,
    })
}

fn task_ref(row: &SqliteRow) -> DigestResult<TaskRef> {
    let task_id = text(row, "task_id")?;
    Ok(TaskRef {
        title: opt_text(row, "title")?,
        company: named(row, "company_id", "company_name")?,
        employee: named(row, "employee_id", "employee_name")?,
        at: time(row, "at")?,
        link: LinkTarget::new(Screen::Task, task_id.clone()),
        task_id,
    })
}

fn review(row: &SqliteRow) -> DigestResult<ReviewDecision> {
    let verdict = match text(row, "to_status")?.as_str() {
        "completed" => ReviewVerdict::Accepted,
        _ => ReviewVerdict::SentBack,
    };
    Ok(ReviewDecision {
        task: task_ref(row)?,
        verdict,
        reason: opt_text(row, "reason")?,
    })
}
