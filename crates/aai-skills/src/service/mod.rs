//! [`SkillService`]: the one object the rest of the application talks to.
//!
//! Responsibilities are split across the sibling modules:
//! `install` (fetch → scan → review → approve, integrity, rollback),
//! `disclosure` (catalogue, load, read), `assign` (scopes and usage),
//! `sources` (registries), `builtin` (first-party starter skills),
//! `proposals` and `proposal_approval` (skills learned from reviewed work)
//! and `curator` (lifecycle upkeep and requirement checks).

mod assign;
mod builtin;
mod curator;
mod disclosure;
mod install;
mod market;
mod official;
mod proposal_approval;
mod proposals;
mod sources;
mod trials;

pub use builtin::{
    BUILTIN_DEFAULT_ON, BUILTIN_FEATURED, BUILTIN_PACKAGE_ID, BUILTIN_VERSION, MOVED_BUILTINS,
};
pub use install::{KEPT_VERSIONS, RestoreRequest};
pub use market::{
    EssentialsPack, MarketItem, MarketOrigin, MarketState, MarketUpdate, Marketplace,
    OFFICIAL_PUBLISHER, TrustState,
};
pub use proposal_approval::INTERRUPTED_APPROVAL;

use crate::error::{SkillError, SkillResult};
use crate::limits::Limits;
use crate::model::{AuditEntry, Package, PackageStatus, VersionState};
use crate::signature::{Ed25519Verifier, SignatureVerifier};
use crate::store::{PackageRow, Store};
use aai_core::{Event, EventBus, EventKind};
use aai_storage::Db;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

/// `aai_core::EventKind` has no skills variants yet. Until it does, skills
/// events are published under this kind and identified by
/// `payload.subsystem == "skills"` and `payload.action`.
pub const SKILLS_EVENT_KIND: EventKind = EventKind::SettingsChanged;

/// Skills, packages, assignment and sources.
///
/// Cloning is cheap; clones share the database pool, the event bus and the
/// data directory.
#[derive(Clone)]
pub struct SkillService {
    db: Db,
    store: Store,
    bus: EventBus,
    data_dir: Arc<PathBuf>,
    limits: Arc<Limits>,
    verifier: Arc<dyn SignatureVerifier>,
    official: Arc<crate::official::OfficialIndex>,
}

impl SkillService {
    /// Create the service. `data_dir` is an application-data directory owned
    /// by this service; installed content lives in
    /// `<data_dir>/packages/<package id>/<version>/` and work in progress in
    /// `<data_dir>/staging/`. Leftover staging directories from a previous
    /// run are removed.
    pub fn new(db: Db, bus: EventBus, data_dir: impl Into<PathBuf>) -> SkillResult<Self> {
        let data_dir = data_dir.into();
        let data_dir = std::path::absolute(&data_dir)
            .map_err(|e| SkillError::io("resolving the skills data directory", e))?;
        let staging = data_dir.join("staging");
        if staging.exists() {
            std::fs::remove_dir_all(&staging)
                .map_err(|e| SkillError::io("clearing the staging directory", e))?;
        }
        for dir in [data_dir.join("packages"), staging] {
            std::fs::create_dir_all(&dir)
                .map_err(|e| SkillError::io(format!("creating {}", dir.display()), e))?;
        }
        Ok(Self {
            store: Store::new(db.pool().clone()),
            db,
            bus,
            data_dir: Arc::new(data_dir),
            limits: Arc::new(Limits::default()),
            verifier: Arc::new(Ed25519Verifier),
            official: Arc::new(crate::official::OfficialIndex::embedded().clone()),
        })
    }

    /// Replace the default size and count limits.
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = Arc::new(limits);
        self
    }

    /// Replace the default Ed25519 signature verifier.
    pub fn with_verifier(mut self, verifier: Arc<dyn SignatureVerifier>) -> Self {
        self.verifier = verifier;
        self
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The directory this service keeps its files in.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Absolute path of an install directory stored relative to the data directory.
    pub(crate) fn abs(&self, relative: &str) -> PathBuf {
        self.data_dir.join(relative)
    }

    /// A fresh private directory under `staging/`.
    pub(crate) fn new_scratch(&self) -> SkillResult<PathBuf> {
        let dir = self
            .data_dir
            .join("staging")
            .join(Uuid::now_v7().to_string());
        std::fs::create_dir_all(&dir)
            .map_err(|e| SkillError::io("creating a staging directory", e))?;
        Ok(dir)
    }

    /// Remove a scratch directory. Failure is logged, not returned: the
    /// operation that used it has already produced its real result, and
    /// leftovers are cleared at the next start.
    pub(crate) fn discard_scratch(&self, dir: &Path) {
        if let Err(e) = std::fs::remove_dir_all(dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(dir = %dir.display(), error = %e, "could not remove skills staging directory");
        }
    }

    /// Append to the skills audit trail and the application event log, and publish on the bus.
    pub(crate) async fn record(
        &self,
        action: &'static str,
        package: Option<&str>,
        version: Option<&str>,
        summary: String,
        detail: Value,
    ) -> SkillResult<()> {
        let mut payload = json!({ "subsystem": "skills", "action": action, "package_id": package, "version": version });
        if let (Some(obj), Value::Object(extra)) = (payload.as_object_mut(), &detail) {
            for (k, v) in extra {
                obj.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        let event = Event::new(SKILLS_EVENT_KIND, summary, payload);
        self.store
            .insert_audit(&AuditEntry {
                id: event.id.to_string(),
                at: event.at,
                action: action.to_string(),
                package_id: package.map(str::to_string),
                version: version.map(str::to_string),
                detail,
            })
            .await?;
        self.db.events().append(&event).await?;
        self.bus.publish(event);
        Ok(())
    }

    /// The skills audit trail, newest first, optionally for one package.
    pub async fn audit_log(
        &self,
        package_id: Option<&str>,
        limit: i64,
    ) -> SkillResult<Vec<AuditEntry>> {
        Ok(self.store.audit(package_id, limit).await?)
    }

    /// Derive the user-facing package view from its row and version states.
    pub(crate) async fn package_view(&self, row: PackageRow) -> SkillResult<Package> {
        let states = self.store.version_states(&row.id).await?;
        let status = match &row.active_version {
            Some(active) => {
                let active_state = states.iter().find(|(v, _)| v == active).map(|(_, s)| *s);
                if active_state != Some(VersionState::Approved) {
                    // Quarantined, or a missing/odd row: either way nothing is served.
                    PackageStatus::Quarantined
                } else if !row.enabled {
                    PackageStatus::Disabled
                } else {
                    let pending = states.iter().any(|(v, s)| v != active && s.is_undecided());
                    let newer_listed = self
                        .store
                        .listed_versions(&row.id)
                        .await?
                        .iter()
                        .any(|v| crate::prepare::offers_update(active, v));
                    if pending || newer_listed {
                        PackageStatus::UpdateAvailable
                    } else {
                        PackageStatus::Installed
                    }
                }
            }
            None => {
                let has = |state: VersionState| states.iter().any(|(_, s)| *s == state);
                if has(VersionState::PendingReview) {
                    PackageStatus::PendingReview
                } else if has(VersionState::Quarantined) {
                    PackageStatus::Quarantined
                } else if has(VersionState::Scanned) {
                    PackageStatus::Scanned
                } else if has(VersionState::Fetched) {
                    PackageStatus::Fetched
                } else {
                    PackageStatus::Rejected
                }
            }
        };
        Ok(Package {
            id: row.id,
            name: row.name,
            publisher: row.publisher,
            active_version: row.active_version,
            previous_version: row.previous_version,
            enabled: row.enabled,
            first_party: row.first_party,
            source_id: row.source_id,
            status,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

/// How an actor is named in audit entries and proposal records.
pub(crate) fn actor_label(actor: &aai_security::Actor) -> String {
    use aai_security::Actor;
    match actor {
        Actor::Human(h) => format!("user {}", h.user_id()),
        Actor::Employee(e) => format!("employee {e}"),
        Actor::System => "system".into(),
        Actor::Device(d) => format!("device {d}"),
    }
}

/// Run blocking filesystem work off the async executor.
pub(crate) async fn blocking<T, F>(f: F) -> SkillResult<T>
where
    F: FnOnce() -> SkillResult<T> + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(result) => result,
        Err(e) => Err(SkillError::io(
            "a background file operation did not finish",
            std::io::Error::other(e),
        )),
    }
}
