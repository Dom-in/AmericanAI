//! AmericanAI company bundles: share a company setup safely.
//!
//! * **Export** ([`BundleServices::export_company`]) writes a versioned JSON
//!   [`Bundle`]: company profile and policy, departments, employee
//!   definitions (instructions, role, proficiencies, model ids as hints),
//!   skill assignments (references only), automations, MCP server
//!   definitions (command or URL) and Knowledge Base documents. It never
//!   reads what employees remember, lessons,
//!   transcripts, task history, audit records, accounts, keys, secret
//!   references or Bridge devices; local paths and secret-looking values
//!   become placeholders the importer fills in.
//! * **One employee's job** ([`BundleServices::employee_template`]): the job
//!   without its holder or the company, for sharing as a template. Known
//!   names, links, addresses, ids and long numbers are removed as well.
//! * **Import** is two steps. [`BundleServices::preview`] validates the
//!   untrusted bundle and returns an [`ImportPlan`] listing every item, the
//!   state it will be created in, warnings and the values the owner must
//!   supply. [`BundleServices::apply`] then creates everything on behalf of
//!   a verified [`aai_security::HumanActor`]: employees offline with no
//!   account or file access, skills assigned but switched off, automations
//!   paused, MCP servers disabled, untrusted and without launch approval.
//!   Settings looser than this installation's defaults (approval policy,
//!   extra tools, employee tool grants, decision authority) are listed as
//!   [`PermissionChange`]s and applied only when the owner accepts each one.
//! * **Integrity**: a SHA-256 of the canonical payload is stored and checked
//!   on import. It detects corruption and editing, not authorship.
//!
//! See the crate README for the format and the application wiring.

pub mod error;
mod export;
mod import;
pub mod integrity;
pub mod limits;
pub mod model;
mod parse;
pub mod permissions;
pub mod plan;
pub mod scrub;
mod services;

pub use error::{BundleError, BundleResult};
pub use export::{
    EmployeeTemplate, ExportOutcome, ExportedDocuments, FoundPiece, KnownNames, Piece, PieceKind,
    Place,
};
pub use import::ImportReport;
pub use limits::Limits;
pub use model::{
    BUNDLE_FORMAT, BUNDLE_SCHEMA_VERSION, Bundle, OriginDef, Payload, Placeholder, PlaceholderKind,
};
pub use parse::{parse_bundle, validate_payload};
pub use permissions::PermissionChange;
pub use plan::{
    EmployeeInstructions, ImportPlan, InputRequest, ItemKind, PlanItem, PlannedAction, TextOrigin,
};
pub use services::{BundleServices, EmployeeOrigins};

/// Serialize a bundle as pretty JSON, the form written to a `.json` file.
pub fn to_json(bundle: &Bundle) -> BundleResult<String> {
    Ok(serde_json::to_string_pretty(bundle)?)
}
