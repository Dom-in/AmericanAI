//! The query surface the UI talks to.

use crate::activity::{self, ActivitySeries, HandoverOutcomes, IncidentList, RecoveryStats};
use crate::error::AnalyticsResult;
use crate::filter::{Filter, Page, Paged};
use crate::measured::Measured;
use crate::overview::{self, Overview};
use crate::projects::{self, BurnChart, ProjectReport, ProjectSummary};
use crate::range::{Bucket, Range, TimeRange, UtcOffset};
use crate::report::store::{self, ReportSchedule, SavedDefinition, SnapshotInfo, StoredSnapshot};
use crate::report::{self, Cadence, Report, ReportDefinition};
use crate::resources::health::{Availability, ProviderLimits};
use crate::resources::spend::Budget;
use crate::resources::usage::{
    self, ErrorBreakdown, UsageFigures, UsageGroup, UsagePoint, UsageRow,
};
use crate::resources::{self, AccountResources, ModelQuality, SwitchSummary};
use crate::schedule_cost::{self, RunCost};
use crate::stats::Distribution;
use crate::task_cost::{self, TaskHistory, TaskSpend};
use crate::workforce::{self, WorkforceGroup, WorkforceRow};
use aai_core::id::{AccountId, CompanyId, ProjectId, TaskId};
use aai_storage::Db;
use chrono::{DateTime, Utc};
use sqlx::SqlitePool;

/// Read-only analytics over the application database, plus storage for saved
/// reports. Cheap to clone; holds only the database handle.
///
/// Every method computes from stored rows at the time of the call. Nothing
/// is cached and nothing is estimated.
#[derive(Clone)]
pub struct AnalyticsService {
    db: Db,
    /// Fixed "now", for reproducible reports and tests.
    now: Option<DateTime<Utc>>,
}

impl AnalyticsService {
    pub fn new(db: Db) -> Self {
        Self { db, now: None }
    }

    /// A service that treats `now` as the current time ("as of" queries,
    /// reproducible reports, tests).
    pub fn as_of(db: Db, now: DateTime<Utc>) -> Self {
        Self { db, now: Some(now) }
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.now.unwrap_or_else(aai_core::now)
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        self.db.pool()
    }

    /// Pin a requested range to instants in the user's UTC offset.
    pub fn resolve(&self, range: Range, offset: UtcOffset) -> AnalyticsResult<TimeRange> {
        range.resolve(self.now(), offset)
    }

    // ---- Overview -------------------------------------------------------

    /// All dashboard tiles for one company in one call.
    pub async fn overview(
        &self,
        company: CompanyId,
        range: &TimeRange,
    ) -> AnalyticsResult<Overview> {
        overview::overview(self.pool(), company, range, self.now()).await
    }

    // ---- Schedule cost ----------------------------------------------------

    /// What the newest `limit` finished runs of an automation recorded,
    /// newest first: the basis of its monthly cost range.
    pub async fn automation_run_costs(
        &self,
        workflow: uuid::Uuid,
        limit: u32,
    ) -> AnalyticsResult<Vec<RunCost>> {
        schedule_cost::run_costs(self.pool(), workflow, limit).await
    }

    // ---- Task cost --------------------------------------------------------

    /// Everything one task's model requests recorded, cache tokens included.
    pub async fn task_spend(&self, task: TaskId) -> AnalyticsResult<TaskSpend> {
        task_cost::task_spend(self.pool(), task).await
    }

    /// What the newest `limit` finished tasks of the same company and
    /// category used, one sample per task; `None` when there is none.
    pub async fn similar_task_usage(
        &self,
        task: TaskId,
        limit: u32,
    ) -> AnalyticsResult<Option<TaskHistory>> {
        task_cost::similar_tasks(self.pool(), task, limit).await
    }

    /// The same for a task that does not exist yet: the newest `limit`
    /// finished tasks of `company` in `category`.
    pub async fn category_usage(
        &self,
        company: CompanyId,
        category: &str,
        limit: u32,
    ) -> AnalyticsResult<Option<TaskHistory>> {
        task_cost::category_history(self.pool(), &company.to_string(), category, None, limit).await
    }

    // ---- AI resources ---------------------------------------------------

    /// Requests, tokens and cost of everything the filter selects.
    pub async fn usage_totals(
        &self,
        filter: &Filter,
        range: &TimeRange,
    ) -> AnalyticsResult<UsageFigures> {
        Ok(usage::totals(self.pool(), filter, range).await?.figures())
    }

    /// Usage per account / provider / model / employee / ..., busiest first.
    pub async fn usage_breakdown(
        &self,
        filter: &Filter,
        range: &TimeRange,
        group: UsageGroup,
        page: Page,
    ) -> AnalyticsResult<Paged<UsageRow>> {
        usage::breakdown(self.pool(), filter, range, group, page).await
    }

    /// Usage per time bucket; every bucket of the range is present.
    pub async fn usage_series(
        &self,
        filter: &Filter,
        range: &TimeRange,
        bucket: Bucket,
    ) -> AnalyticsResult<Vec<UsagePoint>> {
        usage::series(self.pool(), filter, range, bucket).await
    }

    /// Failures by recorded error kind and by failure class.
    pub async fn error_breakdown(
        &self,
        filter: &Filter,
        range: &TimeRange,
    ) -> AnalyticsResult<ErrorBreakdown> {
        usage::errors(self.pool(), filter, range).await
    }

    /// Latency percentiles (ms) over successful requests.
    pub async fn latency(
        &self,
        filter: &Filter,
        range: &TimeRange,
    ) -> AnalyticsResult<Measured<Distribution>> {
        usage::latency(self.pool(), filter, range).await
    }

    /// Router fallbacks and agent model switches recorded in the range.
    pub async fn switches(
        &self,
        filter: &Filter,
        range: &TimeRange,
    ) -> AnalyticsResult<SwitchSummary> {
        resources::switches(self.pool(), filter, range).await
    }

    /// One entry per provider account with health, usage, errors, latency,
    /// availability, budget and limit information.
    pub async fn account_resources(
        &self,
        filter: &Filter,
        range: &TimeRange,
    ) -> AnalyticsResult<Vec<AccountResources>> {
        resources::accounts(self.pool(), filter, range, self.now()).await
    }

    /// Recorded health changes, cooldowns and time unavailable of one account.
    pub async fn account_availability(
        &self,
        account: AccountId,
        range: &TimeRange,
    ) -> AnalyticsResult<Availability> {
        let id = account.to_string();
        let history = resources::health::health_history(self.pool(), range.end).await?;
        Ok(resources::health::availability_from_history(
            &id,
            history.get(&id).map_or(&[][..], Vec::as_slice),
            range,
            self.now(),
        ))
    }

    /// What is known about an account's provider-side limits (today: only
    /// recorded limit errors and the current cooldown; the rest is `Unknown`).
    pub async fn provider_limits(
        &self,
        account: AccountId,
        range: &TimeRange,
    ) -> AnalyticsResult<ProviderLimits> {
        resources::health::provider_limits(self.pool(), &account.to_string(), range, self.now())
            .await
    }

    /// This month's spend of a company against its monthly budget.
    pub async fn company_budget(
        &self,
        company: CompanyId,
        offset: UtcOffset,
    ) -> AnalyticsResult<Budget> {
        resources::company_budget(self.pool(), company, self.now(), offset).await
    }

    /// The router's measured statistics per (account, model, task kind). All-time totals.
    pub async fn model_quality(&self, filter: &Filter) -> AnalyticsResult<Vec<ModelQuality>> {
        resources::model_quality(self.pool(), filter).await
    }

    // ---- Workforce ------------------------------------------------------

    /// Workforce figures per employee, per department, or for the whole selection.
    pub async fn workforce(
        &self,
        filter: &Filter,
        range: &TimeRange,
        group: WorkforceGroup,
        page: Page,
    ) -> AnalyticsResult<Paged<WorkforceRow>> {
        workforce::workforce(self.pool(), filter, range, group, page, self.now()).await
    }

    // ---- Projects -------------------------------------------------------

    /// One row per project of a company, newest first.
    pub async fn project_summaries(
        &self,
        company: CompanyId,
        page: Page,
        offset: UtcOffset,
    ) -> AnalyticsResult<Paged<ProjectSummary>> {
        projects::project_summaries(self.pool(), company, page, self.now(), offset).await
    }

    /// Progress, milestones, cost, risk, throughput and forecast of one project.
    pub async fn project_report(
        &self,
        project: ProjectId,
        offset: UtcOffset,
    ) -> AnalyticsResult<ProjectReport> {
        projects::project_report(self.pool(), project, self.now(), offset).await
    }

    /// Burn-up / burn-down of one project.
    pub async fn burn_chart(
        &self,
        project: ProjectId,
        range: &TimeRange,
        bucket: Bucket,
    ) -> AnalyticsResult<BurnChart> {
        projects::burn_chart(self.pool(), project, range, bucket, self.now()).await
    }

    // ---- Activity and reliability ---------------------------------------

    /// Recorded events per kind per time bucket.
    pub async fn activity_series(
        &self,
        filter: &Filter,
        range: &TimeRange,
        bucket: Bucket,
    ) -> AnalyticsResult<ActivitySeries> {
        activity::activity_series(self.pool(), filter, range, bucket).await
    }

    /// Failures, emergency stops, crash recoveries, uncertain tool executions.
    pub async fn incidents(
        &self,
        filter: &Filter,
        range: &TimeRange,
        page: Page,
    ) -> AnalyticsResult<IncidentList> {
        activity::incidents(self.pool(), filter, range, page).await
    }

    /// Provider failure episodes and the time to recovery.
    pub async fn recovery(
        &self,
        filter: &Filter,
        range: &TimeRange,
    ) -> AnalyticsResult<RecoveryStats> {
        activity::recovery(self.pool(), filter, range, self.now()).await
    }

    /// Whether handed-over runs continued to completion.
    pub async fn handover_outcomes(
        &self,
        filter: &Filter,
        range: &TimeRange,
    ) -> AnalyticsResult<HandoverOutcomes> {
        activity::handover_outcomes(self.pool(), filter, range).await
    }

    // ---- Reports --------------------------------------------------------

    /// Build a report from a definition, from the data as it is now.
    pub async fn build_report(&self, definition: &ReportDefinition) -> AnalyticsResult<Report> {
        report::build(self, definition).await
    }

    pub async fn save_definition(
        &self,
        definition: &ReportDefinition,
    ) -> AnalyticsResult<SavedDefinition> {
        store::save_definition(self.pool(), definition, self.now()).await
    }

    pub async fn update_definition(
        &self,
        id: &str,
        definition: &ReportDefinition,
    ) -> AnalyticsResult<SavedDefinition> {
        store::update_definition(self.pool(), id, definition, self.now()).await
    }

    pub async fn get_definition(&self, id: &str) -> AnalyticsResult<SavedDefinition> {
        store::get_definition(self.pool(), id).await
    }

    /// Saved definitions of a company (`None`: those not tied to a company).
    pub async fn list_definitions(
        &self,
        company: Option<CompanyId>,
    ) -> AnalyticsResult<Vec<SavedDefinition>> {
        store::list_definitions(self.pool(), company).await
    }

    /// Deletes a definition and its schedules. Snapshots built from it remain.
    pub async fn delete_definition(&self, id: &str) -> AnalyticsResult<bool> {
        store::delete_definition(self.pool(), id).await
    }

    /// Store a report exactly as built. The stored copy can never change.
    pub async fn save_snapshot(
        &self,
        report: &Report,
        definition_id: Option<&str>,
    ) -> AnalyticsResult<SnapshotInfo> {
        store::save_snapshot(self.pool(), report, definition_id, self.now()).await
    }

    pub async fn get_snapshot(&self, id: &str) -> AnalyticsResult<StoredSnapshot> {
        store::get_snapshot(self.pool(), id).await
    }

    /// Stored snapshots, newest first, without their data.
    pub async fn list_snapshots(
        &self,
        company: Option<CompanyId>,
        page: Page,
    ) -> AnalyticsResult<Paged<SnapshotInfo>> {
        store::list_snapshots(self.pool(), company, page).await
    }

    pub async fn delete_snapshot(&self, id: &str) -> AnalyticsResult<bool> {
        store::delete_snapshot(self.pool(), id).await
    }

    /// Schedule a saved definition to be generated on a cadence.
    pub async fn schedule_report(
        &self,
        definition_id: &str,
        cadence: Cadence,
    ) -> AnalyticsResult<ReportSchedule> {
        store::create_schedule(self.pool(), definition_id, cadence, self.now()).await
    }

    pub async fn list_schedules(
        &self,
        definition_id: Option<&str>,
    ) -> AnalyticsResult<Vec<ReportSchedule>> {
        store::list_schedules(self.pool(), definition_id).await
    }

    pub async fn set_schedule_enabled(&self, id: &str, enabled: bool) -> AnalyticsResult<bool> {
        store::set_schedule_enabled(self.pool(), id, enabled, self.now()).await
    }

    pub async fn delete_schedule(&self, id: &str) -> AnalyticsResult<bool> {
        store::delete_schedule(self.pool(), id).await
    }

    /// Enabled schedules whose next run time has passed.
    pub async fn due_schedules(&self) -> AnalyticsResult<Vec<ReportSchedule>> {
        store::due_schedules(self.pool(), self.now()).await
    }

    /// Build the scheduled report, store it as a snapshot and move the
    /// schedule to its next run time.
    pub async fn run_schedule(&self, schedule_id: &str) -> AnalyticsResult<SnapshotInfo> {
        let schedule = store::get_schedule(self.pool(), schedule_id).await?;
        let saved = store::get_definition(self.pool(), &schedule.definition_id).await?;
        let report = self.build_report(&saved.definition).await?;
        let snapshot = self.save_snapshot(&report, Some(&saved.id)).await?;
        store::mark_schedule_ran(self.pool(), &schedule, &snapshot.id, self.now()).await?;
        Ok(snapshot)
    }
}
