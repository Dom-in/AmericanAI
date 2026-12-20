//! AmericanAI universal model catalogue.
//!
//! A provider-independent record of every model the owner can use: one entry
//! per (provider account, model id), or per (provider kind, model id) for
//! provider-wide entries. Each entry carries the model's family (a label from
//! a data-driven table, never a gate), context window, max output,
//! capabilities with their source (provider API, manual, or inferred from the
//! name), price per million tokens with currency, source and date, an access
//! tier that defaults to unknown (never free), and the owner's settings.
//!
//! Nothing is seeded. Entries come only from discovery
//! ([`CatalogStore::sync`] with a provider's listing) or from the owner
//! ([`CatalogStore::add_manual`]). Models missing from the latest successful
//! listing are kept and marked unavailable; a failed listing changes nothing.
//!
//! The router reads the catalogue through [`CatalogHints`]; see `WIRING.md`.

mod codec;
pub mod error;
pub mod family;
pub mod hints;
pub mod infer;
pub mod probe;
pub mod query;
pub mod store;
pub mod types;

pub use error::{CatalogError, Result};
pub use family::{FamilyRule, FamilyTable, Matcher};
pub use hints::{CatalogHints, HintsSnapshot, ModelHints};
pub use probe::{
    CheckOutcome, ContextCheck, ProbeChecks, ProbeConfig, SpeedCheck, ToolQuestion, Verdict,
    run_probe,
};
pub use query::{ModelPage, ModelQuery, SortKey};
pub use store::{
    CatalogStore, Clock, ListingStatus, ManualModel, ManualPatch, PriceInput, ProbeReport,
    ScopeListingStatus, SettingsPatch, SkippedModel, SyncOutcome, SyncReport, TierInput, ToolCheck,
};

pub use types::*;
