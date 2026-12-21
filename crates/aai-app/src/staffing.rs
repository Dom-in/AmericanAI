//! Staffing (aai-staffing) connected to the app: the right model for each
//! position, and bosses choosing models for their hires within the rules.
//!
//! * `pool`: the owner's connected pool, the one list chains, hires and
//!   bosses choose from ([`AppCore::connected_pool`]).
//! * `reviews`: measured review results per model from the app's own
//!   records ([`AppCore::staffing_review_stats`]).
//! * `draft`: checks and proposals for a position nobody holds yet (the
//!   "New company" wizard).
//! * `company`: [`AppCore::create_company_with_boss`].
//! * `boss_tool`: the boss's tools to set up its hires' models
//!   ([`register_boss_tools`]).

mod boss_tool;
mod company;
mod draft;
mod pool;
mod reviews;

pub use boss_tool::{OPTIONS_TOOL, PERMISSION, SET_UP_TOOL, register_boss_tools};
pub use company::{CompanyBasics, CreateCompanyRequest, CreatedCompany};
pub(crate) use draft::staffing_err;
pub use draft::{BossChoice, draft_employee_id};
pub(crate) use pool::provider_key;
