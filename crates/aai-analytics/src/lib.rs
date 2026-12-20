//! AmericanAI analytics and reports.
//!
//! This crate produces the numbers behind the Overview, Reports, Agents,
//! Departments, Projects and AI Resources screens. One rule defines it:
//!
//! **every figure is computed from recorded data, and anything that was not
//! recorded is reported as unknown - never estimated silently, never invented.**
//!
//! * [`Measured`] carries each figure with its [`Basis`] (how it was obtained)
//!   and [`Coverage`] (how complete the inputs were). A sum over rows with
//!   missing values is the known subtotal, flagged as a lower bound.
//! * Projections are a separate type ([`Projection`]) that states its method
//!   and is withheld below a stated minimum of data.
//! * Reports ([`report`]) are structured data plus notes on basis and
//!   coverage; their narrative is templated from the numbers.
//!
//! The crate depends only on `aai-core` and `aai-storage` and reads the other
//! crates' tables with SQL. The table/column contract it relies on is listed
//! in the README and exercised by `tests/it/contract.rs`.
//!
//! Entry point: [`AnalyticsService`].

pub mod activity;
pub mod error;
mod events;
pub mod filter;
pub mod measured;
pub mod overview;
pub mod projection;
pub mod projects;
pub mod range;
pub mod report;
pub mod resources;
pub mod schedule_cost;
mod scope;
mod service;
mod sql;
pub mod stats;
pub mod task_cost;
pub mod workforce;

pub use error::{AnalyticsError, AnalyticsResult};
pub use filter::{Dimension, Filter, Page, Paged};
pub use measured::{Basis, Coverage, Measured};
pub use overview::Overview;
pub use projection::Projection;
pub use range::{Bucket, BucketSpan, Range, RangePreset, TimeRange, UtcOffset};
pub use report::render::{CsvFile, to_csv, to_json, to_markdown};
pub use report::{BuiltinReport, Cadence, Report, ReportDefinition, ReportSection, SectionKind};
pub use service::AnalyticsService;
pub use stats::Distribution;
