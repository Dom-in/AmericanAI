//! Reports: a definition (which sections, which filter, which range) is
//! turned into structured data plus per-section notes on basis and coverage,
//! and rendered to Markdown, CSV and JSON.
//!
//! Narrative sentences are templates filled with the computed figures. No
//! language model is involved and no sentence says more than its numbers do.

pub mod render;
mod sections;
pub mod store;
pub mod table;

use crate::error::{AnalyticsError, AnalyticsResult};
use crate::filter::Filter;
use crate::range::{Bucket, Range, RangePreset, TimeRange, UtcOffset};
use crate::service::AnalyticsService;
use aai_core::id::{CompanyId, ProjectId};
use chrono::{DateTime, Datelike, Duration, Utc};
use serde::{Deserialize, Serialize};
use table::Table;

/// The building blocks a report can be made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    /// Dashboard tiles. Needs a company filter.
    Overview,
    /// Requests, tokens and cost: totals, by model, by account, over time.
    Usage,
    /// Spend against user-set monthly limits, with labelled projections.
    Spend,
    /// Errors, latency, fallbacks, availability and limits per account.
    ModelReliability,
    /// Workforce figures per employee.
    Workforce,
    /// Workforce figures per department.
    Departments,
    /// One row per project. Needs a company filter.
    Projects,
    /// Progress, milestones, risk, burn chart, forecast. Needs a project filter.
    ProjectDetail,
    /// Recorded events by kind over time.
    Activity,
    /// Failures, emergency stops, crash recoveries, uncertain tool executions.
    Incidents,
    /// Time to recovery after provider failures, handover outcomes.
    Reliability,
}

impl SectionKind {
    pub const ALL: [SectionKind; 11] = [
        SectionKind::Overview,
        SectionKind::Usage,
        SectionKind::Spend,
        SectionKind::ModelReliability,
        SectionKind::Workforce,
        SectionKind::Departments,
        SectionKind::Projects,
        SectionKind::ProjectDetail,
        SectionKind::Activity,
        SectionKind::Incidents,
        SectionKind::Reliability,
    ];

    pub fn code(self) -> &'static str {
        match self {
            SectionKind::Overview => "overview",
            SectionKind::Usage => "usage",
            SectionKind::Spend => "spend",
            SectionKind::ModelReliability => "model_reliability",
            SectionKind::Workforce => "workforce",
            SectionKind::Departments => "departments",
            SectionKind::Projects => "projects",
            SectionKind::ProjectDetail => "project_detail",
            SectionKind::Activity => "activity",
            SectionKind::Incidents => "incidents",
            SectionKind::Reliability => "reliability",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            SectionKind::Overview => "Overview",
            SectionKind::Usage => "AI usage",
            SectionKind::Spend => "AI spend against limits",
            SectionKind::ModelReliability => "Provider and model reliability",
            SectionKind::Workforce => "Employees",
            SectionKind::Departments => "Departments",
            SectionKind::Projects => "Projects",
            SectionKind::ProjectDetail => "Project status",
            SectionKind::Activity => "Activity",
            SectionKind::Incidents => "Incidents",
            SectionKind::Reliability => "Recovery and handovers",
        }
    }
}

/// What a report contains. Serializable, so it can be saved and scheduled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportDefinition {
    pub name: String,
    pub sections: Vec<SectionKind>,
    #[serde(default)]
    pub filter: Filter,
    pub range: Range,
    /// Granularity of time series; chosen from the range when `None`.
    #[serde(default)]
    pub bucket: Option<Bucket>,
    #[serde(default)]
    pub utc_offset: UtcOffset,
}

impl ReportDefinition {
    pub fn validate(&self) -> AnalyticsResult<()> {
        if self.name.trim().is_empty() {
            return Err(AnalyticsError::invalid("a report needs a name"));
        }
        if self.sections.is_empty() {
            return Err(AnalyticsError::invalid(
                "a report needs at least one section",
            ));
        }
        for s in &self.sections {
            let needs = match s {
                SectionKind::Overview | SectionKind::Projects if self.filter.company.is_none() => {
                    Some("company")
                }
                SectionKind::ProjectDetail if self.filter.project.is_none() => Some("project"),
                _ => None,
            };
            if let Some(what) = needs {
                return Err(AnalyticsError::invalid(format!(
                    "the \"{}\" section needs a {what} filter",
                    s.title()
                )));
            }
        }
        Ok(())
    }
}

/// The definitions that ship with the product.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinReport {
    DailySummary,
    WeeklyCompany,
    ProjectStatus,
    AiSpend,
    AgentPerformance,
    Reliability,
}

impl BuiltinReport {
    pub const ALL: [BuiltinReport; 6] = [
        BuiltinReport::DailySummary,
        BuiltinReport::WeeklyCompany,
        BuiltinReport::ProjectStatus,
        BuiltinReport::AiSpend,
        BuiltinReport::AgentPerformance,
        BuiltinReport::Reliability,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BuiltinReport::DailySummary => "Daily summary",
            BuiltinReport::WeeklyCompany => "Weekly company report",
            BuiltinReport::ProjectStatus => "Project status",
            BuiltinReport::AiSpend => "AI spend",
            BuiltinReport::AgentPerformance => "Agent performance",
            BuiltinReport::Reliability => "Reliability",
        }
    }

    /// The definition for a company. `ProjectStatus` additionally needs a
    /// project; every other report ignores `project`.
    pub fn definition(
        self,
        company: CompanyId,
        project: Option<ProjectId>,
        utc_offset: UtcOffset,
    ) -> AnalyticsResult<ReportDefinition> {
        use SectionKind as S;
        let (sections, preset): (Vec<S>, RangePreset) = match self {
            BuiltinReport::DailySummary => (
                vec![S::Overview, S::Usage, S::Incidents],
                RangePreset::Yesterday,
            ),
            BuiltinReport::WeeklyCompany => (
                vec![
                    S::Overview,
                    S::Projects,
                    S::Departments,
                    S::Workforce,
                    S::Usage,
                    S::Incidents,
                ],
                RangePreset::LastWeek,
            ),
            BuiltinReport::ProjectStatus => (vec![S::ProjectDetail], RangePreset::Last30Days),
            BuiltinReport::AiSpend => (vec![S::Spend, S::Usage], RangePreset::ThisMonth),
            BuiltinReport::AgentPerformance => {
                (vec![S::Workforce, S::Departments], RangePreset::Last30Days)
            }
            BuiltinReport::Reliability => (
                vec![S::ModelReliability, S::Reliability, S::Incidents],
                RangePreset::Last7Days,
            ),
        };
        let mut filter = Filter::company(company);
        if self == BuiltinReport::ProjectStatus {
            filter.project = Some(project.ok_or_else(|| {
                AnalyticsError::invalid("the Project status report needs a project")
            })?);
        }
        Ok(ReportDefinition {
            name: self.name().to_string(),
            sections,
            filter,
            range: preset.into(),
            bucket: None,
            utc_offset,
        })
    }
}

/// One section of a built report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReportSection {
    pub kind: SectionKind,
    pub title: String,
    /// Sentences templated from the figures of this section.
    pub narrative: Vec<String>,
    pub tables: Vec<Table>,
    /// How the figures were obtained and how complete their inputs were.
    pub notes: Vec<String>,
    /// The full structured result the section was rendered from.
    pub data: serde_json::Value,
}

/// A built report: self-contained, so that storing it preserves exactly what
/// was known when it was generated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub title: String,
    pub definition: ReportDefinition,
    pub generated_at: DateTime<Utc>,
    /// The range the definition resolved to at generation time.
    pub range: TimeRange,
    pub bucket: Bucket,
    pub sections: Vec<ReportSection>,
}

pub(crate) async fn build(
    svc: &AnalyticsService,
    definition: &ReportDefinition,
) -> AnalyticsResult<Report> {
    definition.validate()?;
    let now = svc.now();
    let range = definition.range.resolve(now, definition.utc_offset)?;
    let bucket = definition
        .bucket
        .unwrap_or_else(|| Bucket::suggested(&range));
    let ctx = sections::Ctx {
        svc,
        filter: &definition.filter,
        range: &range,
        bucket,
    };
    let mut built = Vec::with_capacity(definition.sections.len());
    for kind in &definition.sections {
        built.push(sections::build(&ctx, *kind).await?);
    }
    Ok(Report {
        title: definition.name.clone(),
        definition: definition.clone(),
        generated_at: now,
        range,
        bucket,
        sections: built,
    })
}

/// When a scheduled report is due, in the local time of `utc_offset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "snake_case")]
pub enum Cadence {
    Day {
        /// Minutes after local midnight, 0..1440.
        minute_of_day: u16,
        utc_offset: UtcOffset,
    },
    Week {
        /// 0 = Monday ... 6 = Sunday.
        weekday: u8,
        minute_of_day: u16,
        utc_offset: UtcOffset,
    },
    Month {
        /// 1..=28, so that every month has the day.
        day: u8,
        minute_of_day: u16,
        utc_offset: UtcOffset,
    },
}

impl Cadence {
    pub fn validate(&self) -> AnalyticsResult<()> {
        let (minute, ok) = match *self {
            Cadence::Day { minute_of_day, .. } => (minute_of_day, true),
            Cadence::Week {
                weekday,
                minute_of_day,
                ..
            } => (minute_of_day, weekday <= 6),
            Cadence::Month {
                day, minute_of_day, ..
            } => (minute_of_day, (1..=28).contains(&day)),
        };
        if minute < 1440 && ok {
            Ok(())
        } else {
            Err(AnalyticsError::invalid(format!(
                "invalid report schedule: {self:?}"
            )))
        }
    }

    /// The first due time strictly after `after`.
    pub fn next_after(&self, after: DateTime<Utc>) -> DateTime<Utc> {
        let (minute, offset) = match *self {
            Cadence::Day {
                minute_of_day,
                utc_offset,
            }
            | Cadence::Week {
                minute_of_day,
                utc_offset,
                ..
            }
            | Cadence::Month {
                minute_of_day,
                utc_offset,
                ..
            } => (i64::from(minute_of_day), utc_offset),
        };
        let today = Bucket::Day.floor(after, offset);
        // Scan forward day by day; a match exists within 31 days for every cadence.
        for d in 0..=62 {
            let day_start = today + Duration::days(d);
            let candidate = day_start + Duration::minutes(minute);
            if candidate <= after {
                continue;
            }
            let local = offset.local(day_start).date();
            let matches = match *self {
                Cadence::Day { .. } => true,
                Cadence::Week { weekday, .. } => {
                    local.weekday().num_days_from_monday() == u32::from(weekday)
                }
                Cadence::Month { day, .. } => local.day() == u32::from(day),
            };
            if matches {
                return candidate;
            }
        }
        // Unreachable for a validated cadence; a day later keeps a corrupt one harmless.
        after + Duration::days(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn builtin_definitions_are_valid() {
        let company = CompanyId::new();
        for b in BuiltinReport::ALL {
            let d = b
                .definition(company, Some(ProjectId::new()), UtcOffset::UTC)
                .unwrap();
            d.validate().unwrap();
            assert_eq!(d.name, b.name());
        }
        assert!(
            BuiltinReport::ProjectStatus
                .definition(company, None, UtcOffset::UTC)
                .is_err()
        );
    }

    #[test]
    fn sections_that_need_a_scope_reject_definitions_without_it() {
        let d = ReportDefinition {
            name: "x".into(),
            sections: vec![SectionKind::Projects],
            filter: Filter::default(),
            range: RangePreset::Today.into(),
            bucket: None,
            utc_offset: UtcOffset::UTC,
        };
        assert!(d.validate().is_err());
        let d = ReportDefinition {
            sections: vec![],
            ..d
        };
        assert!(d.validate().is_err());
    }

    #[test]
    fn definitions_roundtrip_through_json() {
        let d = BuiltinReport::WeeklyCompany
            .definition(
                CompanyId::new(),
                None,
                UtcOffset::from_minutes(120).unwrap(),
            )
            .unwrap();
        let back: ReportDefinition =
            serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn cadence_next_run_times() {
        let o = UtcOffset::from_minutes(120).unwrap();
        // Tuesday 2026-03-10 09:00 UTC = 11:00 local.
        let now = utc("2026-03-10T09:00:00Z");
        let daily = Cadence::Day {
            minute_of_day: 8 * 60,
            utc_offset: o,
        };
        assert_eq!(daily.next_after(now), utc("2026-03-11T06:00:00Z"));
        let daily_later = Cadence::Day {
            minute_of_day: 12 * 60,
            utc_offset: o,
        };
        assert_eq!(daily_later.next_after(now), utc("2026-03-10T10:00:00Z"));
        let weekly = Cadence::Week {
            weekday: 0,
            minute_of_day: 8 * 60,
            utc_offset: o,
        };
        assert_eq!(weekly.next_after(now), utc("2026-03-16T06:00:00Z"));
        let monthly = Cadence::Month {
            day: 1,
            minute_of_day: 0,
            utc_offset: o,
        };
        assert_eq!(monthly.next_after(now), utc("2026-03-31T22:00:00Z"));
        // Exactly at a due time: the next one, not the same one.
        assert_eq!(
            daily.next_after(utc("2026-03-11T06:00:00Z")),
            utc("2026-03-12T06:00:00Z")
        );
    }

    #[test]
    fn cadence_validation() {
        let o = UtcOffset::UTC;
        assert!(
            Cadence::Day {
                minute_of_day: 1440,
                utc_offset: o
            }
            .validate()
            .is_err()
        );
        assert!(
            Cadence::Week {
                weekday: 7,
                minute_of_day: 0,
                utc_offset: o
            }
            .validate()
            .is_err()
        );
        assert!(
            Cadence::Month {
                day: 29,
                minute_of_day: 0,
                utc_offset: o
            }
            .validate()
            .is_err()
        );
        assert!(
            Cadence::Month {
                day: 28,
                minute_of_day: 1439,
                utc_offset: o
            }
            .validate()
            .is_ok()
        );
    }
}
