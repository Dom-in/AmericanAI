//! The Reports screen: cost, performance and workforce reports built by
//! `aai-analytics` from recorded rows only. Every figure carries its basis;
//! what was not recorded is reported as unknown, and projections are labelled
//! as projections by the analytics crate itself.

use crate::AppCore;
use aai_analytics::report::table::Cell;
use aai_analytics::{
    AnalyticsService, Filter, RangePreset, Report, ReportDefinition, SectionKind, UtcOffset,
    to_markdown,
};
use aai_core::CoreResult;
use aai_core::id::CompanyId;
use aai_security::{Action, Actor, Resource};
use serde::{Deserialize, Serialize};

/// The reports the screen offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    /// AI requests, tokens and cost; spend against the limits the owner set.
    Cost,
    /// Provider and model reliability, recovery after failures, incidents.
    Performance,
    /// Work done per employee and per department.
    Workforce,
}

impl ReportKind {
    pub const ALL: [ReportKind; 3] = [
        ReportKind::Cost,
        ReportKind::Performance,
        ReportKind::Workforce,
    ];

    pub fn title(self) -> &'static str {
        match self {
            ReportKind::Cost => "Cost report",
            ReportKind::Performance => "Performance report",
            ReportKind::Workforce => "Workforce report",
        }
    }

    pub fn sections(self) -> Vec<SectionKind> {
        use SectionKind as S;
        match self {
            ReportKind::Cost => vec![S::Usage, S::Spend],
            ReportKind::Performance => vec![S::ModelReliability, S::Reliability, S::Incidents],
            ReportKind::Workforce => vec![S::Workforce, S::Departments],
        }
    }
}

/// What to build.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportRequest {
    pub kind: ReportKind,
    /// `None`: every company, plus usage that belongs to none (chat).
    pub company: Option<CompanyId>,
    pub preset: RangePreset,
    /// The owner's UTC offset, so "today" and weeks are their own.
    pub utc_offset_minutes: i32,
}

/// A built report and the same report as Markdown (for copying).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BuiltReport {
    pub report: Report,
    pub markdown: String,
    /// True when no table of the report has a single value that was recorded
    /// in the period: the screen says so instead of showing empty tables.
    pub nothing_recorded: bool,
}

/// Whether a table row holds anything but labels, zeros and unknowns.
fn row_has_data(row: &[Cell]) -> bool {
    row.iter().any(|c| match c {
        Cell::Int(n) => *n != 0,
        Cell::Number(v) | Cell::Money(v) | Cell::Duration(v) | Cell::Percent(v) => *v != 0.0,
        Cell::Time(_) => true,
        Cell::Text(_) | Cell::Bool(_) | Cell::Unknown => false,
    })
}

pub fn nothing_recorded(report: &Report) -> bool {
    !report
        .sections
        .iter()
        .flat_map(|s| &s.tables)
        .flat_map(|t| &t.rows)
        .any(|r| row_has_data(r))
}

impl AppCore {
    /// Build a report for `actor`. A report on one company needs
    /// `company.view` there; a report on every company needs it for all of
    /// them, so a user limited to some companies must name one. Refusals are
    /// audited by the security service.
    pub async fn report_build(
        &self,
        actor: &Actor,
        request: &ReportRequest,
    ) -> CoreResult<BuiltReport> {
        let resource = request.company.map_or(Resource::App, Resource::Company);
        self.security
            .require(actor, Action::CompanyView, &resource)
            .await?;
        let definition = ReportDefinition {
            name: request.kind.title().to_string(),
            sections: request.kind.sections(),
            filter: Filter {
                company: request.company,
                ..Filter::default()
            },
            range: request.preset.into(),
            bucket: None,
            utc_offset: UtcOffset::from_minutes(request.utc_offset_minutes)?,
        };
        let report = AnalyticsService::new(self.db.clone())
            .build_report(&definition)
            .await?;
        Ok(BuiltReport {
            markdown: to_markdown(&report),
            nothing_recorded: nothing_recorded(&report),
            report,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The local owner's session, as the desktop opens it at startup.
    async fn owner(core: &AppCore) -> Actor {
        let authority = core.security.take_session_authority().unwrap();
        authority.bootstrap_owner("Owner", None).await.unwrap();
        authority.start_unlocked_session().await.unwrap().0.actor()
    }

    #[test]
    fn labels_zeros_and_unknowns_are_not_data() {
        assert!(!row_has_data(&[
            Cell::text("Anthropic"),
            Cell::Int(0),
            Cell::Unknown,
            Cell::Money(0.0)
        ]));
        assert!(row_has_data(&[Cell::text("x"), Cell::Int(3)]));
        assert!(row_has_data(&[Cell::Money(0.02)]));
    }

    /// The webview sends these names (`apps/desktop/src/lib/reports.ts`).
    #[test]
    fn preset_names_are_the_ones_the_screen_sends() {
        let names: Vec<serde_json::Value> = [
            RangePreset::Today,
            RangePreset::Last7Days,
            RangePreset::Last30Days,
            RangePreset::Last90Days,
            RangePreset::ThisMonth,
            RangePreset::LastMonth,
            RangePreset::AllTime,
        ]
        .iter()
        .map(|p| serde_json::to_value(p).unwrap())
        .collect();
        assert_eq!(
            names,
            [
                "today",
                "last7_days",
                "last30_days",
                "last90_days",
                "this_month",
                "last_month",
                "all_time"
            ]
        );
    }

    fn request(kind: ReportKind) -> ReportRequest {
        ReportRequest {
            kind,
            company: None,
            preset: RangePreset::Last7Days,
            utc_offset_minutes: 60,
        }
    }

    #[tokio::test]
    async fn an_empty_installation_reports_nothing_recorded() {
        let core = AppCore::open_in_memory().await.unwrap();
        let owner = owner(&core).await;
        for kind in ReportKind::ALL {
            let built = core.report_build(&owner, &request(kind)).await.unwrap();
            assert!(built.nothing_recorded, "{kind:?}: {}", built.markdown);
            assert_eq!(built.report.sections.len(), kind.sections().len());
        }
    }

    #[tokio::test]
    async fn recorded_usage_is_reported_and_quotas_stay_unknown() {
        let core = AppCore::open_in_memory().await.unwrap();
        let owner = owner(&core).await;
        let at = aai_storage::ts(aai_core::now() - chrono::Duration::hours(1));
        for (id, cost) in [("1", Some(0.25)), ("2", None)] {
            aai_storage::sqlx::query(
                "INSERT INTO model_usage (id, at, account_id, model_id, input_tokens, output_tokens, cost_usd, latency_ms, success)
                 VALUES (?, ?, 'acc', 'm', 10, 5, ?, 12, 1)",
            )
            .bind(id)
            .bind(&at)
            .bind(cost)
            .execute(core.db.pool())
            .await
            .unwrap();
        }
        let built = core
            .report_build(&owner, &request(ReportKind::Cost))
            .await
            .unwrap();
        assert!(!built.nothing_recorded, "{}", built.markdown);
        let text = built.markdown.to_lowercase();
        assert!(text.contains("$0.25"), "{}", built.markdown);
        assert!(
            text.contains("1 of 2"),
            "the uncosted request is stated: {}",
            built.markdown
        );
        assert!(text.contains("quota: unknown"), "{}", built.markdown);

        let bad = core
            .report_build(
                &owner,
                &ReportRequest {
                    utc_offset_minutes: 24 * 60,
                    ..request(ReportKind::Cost)
                },
            )
            .await;
        assert!(
            matches!(bad, Err(aai_core::CoreError::Invalid(_))),
            "{bad:?}"
        );
    }
}
