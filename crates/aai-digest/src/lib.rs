//! The owner's digest: what needs attention, waiting-on-you badges, and a
//! summary of the day. Entirely model-free and read-only.
//!
//! Everything comes from rows other crates already record (tool approvals,
//! tasks and their status history, agent runs, planner sessions, assistant
//! proposals, the comms inbox, notifications, model usage). No figure is
//! estimated: a count that reached its cap says so ([`Count::capped`]), and
//! spend is the sum of recorded costs, reported as unpriced when the costs
//! were not recorded.
//!
//! The crate reads tables directly instead of going through the owning
//! crates' services: the services return whole domain objects without the
//! company and employee names the digest shows, and none offers bounded
//! counts. Every statement is in [`sql`], bounded by a `LIMIT`, and checked
//! against its query plan in `tests/query_plans.rs`.

mod attention;
mod badges;
mod error;
mod model;
pub mod review_risk;
mod rows;
mod spend;
pub mod sql;
mod time;
mod today;

pub use error::{DigestError, DigestResult};
pub use model::*;
pub use time::day_window;

use aai_storage::Db;
use aai_storage::sqlx::SqlitePool;
use chrono::Duration;

/// The owner's key as a comms participant (`aai_comms::Participant::Owner`).
pub const OWNER: &str = "owner";

/// Limits and thresholds for [`DigestReader::needs_attention`].
#[derive(Debug, Clone)]
pub struct AttentionOptions {
    /// Rows read per source (approvals, reviews, runs, ...).
    pub per_kind_limit: u32,
    /// Items returned after ranking.
    pub max_items: usize,
    /// A failed run is listed for this long after its last update.
    pub failure_window: Duration,
    /// A run in a working status with no checkpoint for this long is stalled.
    pub stall_after: Duration,
}

impl Default for AttentionOptions {
    fn default() -> Self {
        Self {
            per_kind_limit: 50,
            max_items: 100,
            failure_window: Duration::hours(24),
            stall_after: Duration::minutes(30),
        }
    }
}

/// Caps for [`DigestReader::badges`].
#[derive(Debug, Clone)]
pub struct BadgeOptions {
    /// Rows counted per source; reaching it marks the count as capped.
    pub cap: u32,
}

impl Default for BadgeOptions {
    fn default() -> Self {
        Self { cap: 1000 }
    }
}

/// Limits for [`DigestReader::today`].
#[derive(Debug, Clone)]
pub struct TodayOptions {
    /// Items kept per section.
    pub list_limit: usize,
    /// Rows read per section; reaching it marks the count as capped.
    pub cap: u32,
    /// Usage rows summed for spend; reaching it marks the call count capped.
    pub spend_cap: u32,
    pub badges: BadgeOptions,
}

impl Default for TodayOptions {
    fn default() -> Self {
        Self {
            list_limit: 20,
            cap: 500,
            spend_cap: 100_000,
            badges: BadgeOptions::default(),
        }
    }
}

/// Reads the digest from the application database.
#[derive(Clone)]
pub struct DigestReader {
    pool: SqlitePool,
}

impl DigestReader {
    pub fn new(db: &Db) -> Self {
        Self {
            pool: db.pool().clone(),
        }
    }

    pub fn from_pool(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}
