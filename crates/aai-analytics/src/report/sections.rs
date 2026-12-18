//! Builders for each report section: query, tabulate, and template the
//! narrative from the figures. A sentence is only emitted for a figure that
//! exists; an unknown figure is reported as unknown with its reason.

use super::table::{Cell, Table, format_duration, format_money, format_percent};
use super::{ReportSection, SectionKind};
use crate::activity::{ACTIVITY_DIMENSIONS, HANDOVER_DIMENSIONS, RECOVERY_DIMENSIONS};
use crate::error::{AnalyticsError, AnalyticsResult};
use crate::filter::{Dimension, Filter, Page};
use crate::measured::{Basis, Measured};
use crate::projection::Projection;
use crate::projects::{Completion, ProgressBasis};
use crate::range::{Bucket, TimeRange};
use crate::resources::health::{LIMITS_UNKNOWN_REASON, recording_gaps};
use crate::resources::spend::Budget;
use crate::resources::usage::{UsageFigures, UsageGroup, UsageRow};
use crate::resources::{QUALITY_DIMENSIONS, SWITCH_DIMENSIONS, SwitchKind};
use crate::service::AnalyticsService;
use crate::stats::Distribution;
use crate::workforce::{GroupKind, WORKFORCE_DIMENSIONS, WorkforceGroup, WorkforceRow};
use serde::Serialize;

mod events;
mod models;
mod narrative;
mod overview;
mod projects;
mod resources;
mod workforce;
use events::*;
use models::*;
use narrative::*;
use overview::*;
use projects::*;
use resources::*;
use workforce::*;

/// Rows shown per table in a report. Longer lists say that they were cut.
const TABLE_LIMIT: u32 = 200;

pub(super) struct Ctx<'a> {
    pub svc: &'a AnalyticsService,
    pub filter: &'a Filter,
    pub range: &'a TimeRange,
    pub bucket: Bucket,
}

struct Builder {
    kind: SectionKind,
    narrative: Vec<String>,
    tables: Vec<Table>,
    notes: Vec<String>,
}

impl Builder {
    fn new(kind: SectionKind) -> Self {
        Self {
            kind,
            narrative: Vec::new(),
            tables: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn say(&mut self, sentence: impl Into<String>) {
        self.narrative.push(sentence.into());
    }

    fn note(&mut self, note: impl Into<String>) {
        let note = note.into();
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// Record how a figure was obtained.
    fn basis<T>(&mut self, label: &str, m: &Measured<T>) {
        self.note(describe_basis(label, m));
    }

    /// Say which filter dimensions this section could not apply.
    fn ignored(&mut self, filter: &Filter, supported: &[Dimension], what: &str) {
        let ignored = filter.ignored_by(supported);
        if !ignored.is_empty() {
            let names: Vec<&str> = ignored.iter().map(|d| d.label()).collect();
            self.note(format!(
                "The {} filter does not apply to {what} and was not used there.",
                names.join(", ")
            ));
        }
    }

    fn finish(self, data: &impl Serialize) -> AnalyticsResult<ReportSection> {
        Ok(ReportSection {
            kind: self.kind,
            title: self.kind.title().to_string(),
            narrative: self.narrative,
            tables: self.tables,
            notes: self.notes,
            data: serde_json::to_value(data)?,
        })
    }
}

pub(super) async fn build(ctx: &Ctx<'_>, kind: SectionKind) -> AnalyticsResult<ReportSection> {
    match kind {
        SectionKind::Overview => overview(ctx).await,
        SectionKind::Usage => usage(ctx).await,
        SectionKind::Spend => spend(ctx).await,
        SectionKind::ModelReliability => model_reliability(ctx).await,
        SectionKind::Workforce => workforce(ctx, WorkforceGroup::Employee, kind).await,
        SectionKind::Departments => workforce(ctx, WorkforceGroup::Department, kind).await,
        SectionKind::Projects => projects(ctx).await,
        SectionKind::ProjectDetail => project_detail(ctx).await,
        SectionKind::Activity => activity(ctx).await,
        SectionKind::Incidents => incidents(ctx).await,
        SectionKind::Reliability => reliability(ctx).await,
    }
}

fn need<T>(value: Option<T>, what: &str, kind: SectionKind) -> AnalyticsResult<T> {
    value.ok_or_else(|| {
        AnalyticsError::invalid(format!(
            "the \"{}\" section needs a {what} filter",
            kind.title()
        ))
    })
}
