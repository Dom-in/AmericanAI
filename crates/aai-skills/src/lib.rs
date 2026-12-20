//! AmericanAI skills and marketplace packages.
//!
//! A *skill* is packaged expertise in the open Agent Skills format: a folder
//! with a `SKILL.md` (YAML frontmatter + Markdown instructions) and optional
//! reference files, assets and scripts. A *package* bundles skills and
//! template files with a manifest that declares what it contains and which
//! permissions it asks for.
//!
//! Everything that arrives from outside is untrusted until the user has
//! reviewed it. The crate's rules, enforced in code rather than by convention:
//!
//! - **Nothing is visible to an agent before approval.** Packages move
//!   through `Fetched → Scanned → PendingReview → Approved | Rejected`.
//! - **Approval is bound to content.** It records the granted permissions (a
//!   subset of those requested) and a SHA-256 over the canonical file set.
//!   Before content is served the installed files are re-hashed; a mismatch
//!   quarantines the package and is logged.
//! - **Updates are never silent.** A new version waits in review with a diff
//!   while the approved version keeps working; rollback is one call.
//! - **Permissions are a ceiling this crate reports** and the tool layer
//!   enforces. A package cannot grant itself anything.
//! - **Nothing is executed and no network is touched.** Scripts are files to
//!   this crate. Git and HTTP go through the [`Fetcher`] trait, which the
//!   application implements with its own network policy.
//!
//! Agents consume skills through progressive disclosure:
//! [`SkillService::catalog_for`] (one line per skill, within a token budget),
//! [`SkillService::load_for`] (full instructions on demand) and
//! [`SkillService::read_file`] (one bundled file, path-safe and size-capped).
//!
//! See the crate README for the verified format facts, the manifest and index
//! formats, and the limits of the static scan.

pub mod catalog;
pub mod curator;
mod error;
mod fetch;
pub mod ingest;
pub mod inventory;
mod limits;
pub mod manifest;
pub mod market;
mod model;
pub mod official;
mod paths;
mod prepare;
pub mod proposal;
pub mod requirements;
pub mod scan;
mod service;
pub mod signature;
pub mod skill;
mod store;
mod trial;
mod unpack;

pub use catalog::{Catalog, CatalogEntry, RankedSkill, estimate_tokens};
pub use curator::{
    CuratorChange, CuratorConfig, CuratorOutcome, CuratorPlan, HeldChange, LifecycleState,
    SkillLifecycle, SkillUpkeep,
};
pub use error::{SkillError, SkillResult};
pub use fetch::{
    AvailablePackage, Fetched, Fetcher, INDEX_FORMAT, IndexEntry, LocalFetcher, Locator,
    PackageIndex, RefreshReport, Source, SourceKind, UpdateNotice,
};
pub use inventory::{FileEntry, FileKind, SkillFile};
pub use limits::Limits;
pub use manifest::{
    ContentKind, Contents, FIRST_PARTY_PREFIX, FsAccess, FsScope, MANIFEST_FILE, PackageManifest,
    Permissions,
};
pub use market::ListingDetails;
pub use model::{
    AllowedTools, Approval, Assignment, AuditEntry, BundledFile, CallerUsage, EffectiveSkill,
    LoadedSkill, Package, PackageDiff, PackageStatus, PackageVersion, Review, Scope, ScopeSet,
    SkillInfo, SkillRef, SkillUsage, SourceId, VersionState,
};
pub use official::{
    MAX_OFFICIAL_FILE_BYTES, MAX_OFFICIAL_FILES, OFFICIAL_DOWNLOAD_HOST, OFFICIAL_INDEX_FORMAT,
    OFFICIAL_SKILL_PREFIX, OfficialIndex, OfficialSkill, official_package_id,
};
pub use paths::PathRejection;
pub use proposal::{
    LEARNED_PACKAGE_PREFIX, ProposalApproval, ProposalInstalled, ProposalOrigin, ProposalSource,
    ProposalState, ProposalStep, ProposeResult, SkillProposal,
};
pub use requirements::{
    EnvState, HostProbe, RequirementKind, RequirementReport, Requirements, SystemHost, Unmet,
};
pub use scan::{Finding, FindingKind, HEURISTIC_NOTICE, ScanReport, Severity};
pub use service::{
    BUILTIN_DEFAULT_ON, BUILTIN_FEATURED, BUILTIN_PACKAGE_ID, BUILTIN_VERSION, EssentialsPack,
    INTERRUPTED_APPROVAL, KEPT_VERSIONS, MOVED_BUILTINS, MarketItem, MarketOrigin, MarketState,
    MarketUpdate, Marketplace, OFFICIAL_PUBLISHER, RestoreRequest, SKILLS_EVENT_KIND, SkillService,
    TrustState,
};
pub use signature::{
    Ed25519Verifier, PublisherVerification, SIGNATURE_FILE, SignatureRecord, SignatureState,
    SignatureVerifier, TrustedPublisher,
};
pub use skill::{
    Diagnostic, DiagnosticLevel, ParseMode, ParsedSkill, SKILL_FILE, SkillFolder, SkillMeta,
    parse_skill_md, read_skill_dir,
};
pub use trial::{
    ExpectCheck, SkillTest, SkillTestInput, SkillTestRun, TEST_EXPECT_MAX_CHARS, TEST_EXPECTS_MAX,
    TEST_INPUT_MAX_CHARS, TEST_NAME_MAX_CHARS, TESTS_PER_SKILL, TestVerdict, check_expects,
};
pub use unpack::unpack_repository_archive;
