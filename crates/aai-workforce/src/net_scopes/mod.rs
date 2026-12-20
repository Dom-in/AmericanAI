//! The network limit of each run's third-party package content (FG-13).
//!
//! [`crate::SkillPreparer`] records, on every activation, which third-party
//! skill packages it put into the run and the hosts the owner granted each
//! (see [`SkillContext::network_scope`](crate::SkillContext::network_scope)).
//! [`crate::RegistryTools`] attaches that to every tool call of the run, and
//! the approval path attaches it to a person-approved call, so the tool
//! layer's gatekeeper can enforce it (see [`aai_tools::NetworkScope`]).
//!
//! The entry is rewritten at every activation and removed when the run ends.
//! With a [`ScopeStore`] (the app always has one) it is also kept in the
//! database (migration 0075) and every change is audited, so a run waiting
//! for a person's approval keeps its limit across a restart
//! ([`RunNetworkScopes::load`]). The only writer is the skills preparer,
//! from grants the owner approved: nothing an agent can call reaches
//! [`RunNetworkScopes::record`], and loading only ever narrows a record to
//! the grants in force now.

mod store;

pub use store::{LoadedScopes, ScopeStore};

use crate::skill_tools::{SKILLS_BEGIN, SKILLS_END, SkillContext};
use aai_core::CoreResult;
use aai_core::id::RunId;
use aai_runtime::Run;
use aai_skills::{FIRST_PARTY_PREFIX, SkillService};
use aai_tools::NetworkScope;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};

/// A run's network limit in the form it is recorded and stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeRecord {
    /// Third-party package id -> the hosts the owner granted it (may be empty).
    pub packages: BTreeMap<String, Vec<String>>,
    /// Set when the run's package content could not be determined: no host is allowed.
    pub closed: Option<String>,
}

impl ScopeRecord {
    pub fn closed(reason: impl Into<String>) -> Self {
        Self {
            packages: BTreeMap::new(),
            closed: Some(reason.into()),
        }
    }

    /// The limit the gatekeeper enforces.
    pub fn to_scope(&self) -> NetworkScope {
        if let Some(why) = &self.closed {
            return NetworkScope::closed(why.clone());
        }
        self.packages
            .iter()
            .fold(NetworkScope::new(), |scope, (package, hosts)| {
                scope.with_package(package.clone(), hosts)
            })
    }
}

#[derive(Debug)]
struct Entry {
    record: ScopeRecord,
    scope: Arc<NetworkScope>,
    /// False when storing it failed, so the next activation tries again.
    stored: bool,
}

/// Shared between the skills preparer (writer) and the tool executors (readers).
#[derive(Default)]
pub struct RunNetworkScopes {
    runs: RwLock<HashMap<RunId, Entry>>,
    store: Option<ScopeStore>,
}

impl std::fmt::Debug for RunNetworkScopes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunNetworkScopes")
            .field("persistent", &self.store.is_some())
            .finish_non_exhaustive()
    }
}

impl RunNetworkScopes {
    /// Kept in memory only (tests, and tools used without the app).
    pub fn new() -> Self {
        Self::default()
    }

    /// Kept in the database too, with every change audited.
    pub fn persistent(store: ScopeStore) -> Self {
        Self {
            runs: RwLock::default(),
            store: Some(store),
        }
    }

    fn write_lock(&self) -> std::sync::RwLockWriteGuard<'_, HashMap<RunId, Entry>> {
        match self.runs.write() {
            Ok(g) => g,
            // A panic while holding the lock cannot leave the map half-written
            // (insert and remove are single operations): keep using it.
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Put `record` in force in memory. Returns whether anything is left to
    /// store: false when the same record is already in force and stored.
    fn put(&self, run: RunId, record: Option<&ScopeRecord>) -> bool {
        let mut runs = self.write_lock();
        let unchanged = match (runs.get(&run), record) {
            (Some(e), Some(r)) => e.stored && e.record == *r,
            (None, None) => true,
            _ => false,
        };
        match record {
            Some(r) => {
                runs.insert(
                    run,
                    Entry {
                        record: r.clone(),
                        scope: Arc::new(r.to_scope()),
                        stored: unchanged || self.store.is_none(),
                    },
                );
            }
            None => {
                runs.remove(&run);
            }
        }
        !unchanged
    }

    fn mark_stored(&self, run: RunId, record: &ScopeRecord, stored: bool) {
        let mut runs = self.write_lock();
        if let Some(e) = runs.get_mut(&run)
            && e.record == *record
        {
            e.stored = stored;
        }
    }

    /// Record the run's limit (`None` removes it). The limit is in force
    /// before this returns; with a store it is also written and audited.
    /// Only the skills preparer calls this, from the owner's grants.
    pub(crate) async fn record(&self, run: RunId, record: Option<ScopeRecord>, cause: &str) {
        let changed = self.put(run, record.as_ref());
        let Some(store) = &self.store else { return };
        if !changed {
            return;
        }
        let stored = store.write(run, record.as_ref(), cause).await;
        if let Some(r) = &record {
            self.mark_stored(run, r, stored);
        }
    }

    pub fn get(&self, run: RunId) -> Option<Arc<NetworkScope>> {
        let runs = match self.runs.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        runs.get(&run).map(|e| e.scope.clone())
    }

    /// Put the stored limits of unfinished runs back in force, at startup and
    /// before any run continues. Each is narrowed to what the owner grants
    /// now (a revoked or uninstalled package keeps no host), and a run that
    /// carries third-party content without a usable record is closed.
    /// Without a store there is nothing to load.
    pub async fn load(&self, skills: &SkillService) -> CoreResult<LoadedScopes> {
        let Some(store) = &self.store else {
            return Ok(LoadedScopes::default());
        };
        let (records, report) = store.load(skills).await?;
        let mut runs = self.write_lock();
        for (run, record) in records {
            let scope = Arc::new(record.to_scope());
            runs.insert(
                run,
                Entry {
                    record,
                    scope,
                    stored: true,
                },
            );
        }
        Ok(report)
    }
}

/// The third-party packages whose skills the stored skills block of a run's
/// instructions names. Text inside a skill can only add names here (which
/// closes a run), never hide its own package's entry.
pub(crate) fn third_party_packages_in(instructions: &str) -> Vec<String> {
    let Some(start) = instructions.find(SKILLS_BEGIN) else {
        return Vec::new();
    };
    let block = &instructions[start..];
    let block = match block.find(SKILLS_END) {
        Some(end) => &block[..end],
        None => block,
    };
    let mut out: Vec<String> = block
        .lines()
        .filter(|l| l.starts_with("<skill name=\""))
        .filter_map(|l| {
            let rest = &l[l.find(" package=\"")? + " package=\"".len()..];
            Some(rest[..rest.find('"')?].to_string())
        })
        .filter(|p| !p.starts_with(FIRST_PARTY_PREFIX))
        .collect();
    out.sort();
    out.dedup();
    out
}

impl SkillContext {
    /// The network limit this block puts on its run: `None` when no
    /// third-party package's skill is in it, otherwise the hosts the owner
    /// granted each such package (a package granted none adds nothing).
    pub fn network_scope(&self) -> Option<NetworkScope> {
        self.network_record().map(|r| r.to_scope())
    }

    /// [`Self::network_scope`] in its recorded form.
    pub fn network_record(&self) -> Option<ScopeRecord> {
        if self.network.is_empty() {
            return None;
        }
        Some(ScopeRecord {
            packages: self.network.clone(),
            closed: None,
        })
    }
}

/// The scope to record after the skills preparer ran for `run`. When the
/// block could not be built, the stored instructions may still carry an
/// earlier one; then nothing is known about its packages and the run gets
/// no network from its package content until the next activation works.
pub(crate) fn scope_after_prepare(
    run: &Run,
    applied: &CoreResult<SkillContext>,
) -> Option<ScopeRecord> {
    match applied {
        Ok(ctx) => ctx.network_record(),
        Err(_) if run.state.identity.instructions.contains(SKILLS_BEGIN) => Some(
            ScopeRecord::closed("the run's installed skills could not be checked"),
        ),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_third_party_skills_put_a_limit_on_the_run() {
        let mut ctx = SkillContext::default();
        assert!(ctx.network_scope().is_none());
        ctx.network
            .insert("acme.tools".into(), vec!["api.acme.com".into()]);
        ctx.network.insert("silent.pkg".into(), vec![]);
        let scope = ctx.network_scope().unwrap();
        assert_eq!(scope.packages(), ["acme.tools", "silent.pkg"]);
        let ok = aai_tools::NetTargets::url("https://api.acme.com/");
        let aai_tools::NetTargets::Urls(urls) = ok else {
            panic!()
        };
        assert!(scope.check_url(&urls[0]).is_ok());
        let aai_tools::NetTargets::Urls(bad) = aai_tools::NetTargets::url("https://example.com/")
        else {
            panic!()
        };
        assert!(scope.check_url(&bad[0]).is_err());
    }

    fn pkg(id: &str, host: &str) -> ScopeRecord {
        ScopeRecord {
            packages: BTreeMap::from([(id.to_string(), vec![host.to_string()])]),
            closed: None,
        }
    }

    #[test]
    fn scopes_are_set_replaced_and_removed_per_run() {
        let scopes = RunNetworkScopes::new();
        let (a, b) = (RunId::new(), RunId::new());
        assert!(scopes.get(a).is_none());
        scopes.put(a, Some(&pkg("p", "x.example")));
        scopes.put(b, Some(&ScopeRecord::closed("unknown")));
        assert_eq!(scopes.get(a).unwrap().packages(), ["p"]);
        assert!(scopes.get(b).unwrap().is_closed());
        scopes.put(a, Some(&pkg("q", "y.example")));
        assert_eq!(scopes.get(a).unwrap().packages(), ["q"]);
        scopes.put(a, None);
        assert!(scopes.get(a).is_none());
        assert!(scopes.get(b).is_some());
    }

    #[test]
    fn the_skills_block_names_its_third_party_packages() {
        let text = format!(
            "Be precise.\n\n{SKILLS_BEGIN}\npreamble\n\
             <skill name=\"fetcher\" package=\"acme.net\" version=\"1.0.0\">\nbody\n</skill>\n\
             <skill name=\"plan\" package=\"americanai.core\" version=\"1\">\nbody\n</skill>\n\
             {SKILLS_END}\n\n<skill name=\"x\" package=\"after.block\" version=\"1\">"
        );
        assert_eq!(third_party_packages_in(&text), ["acme.net"]);
        assert!(third_party_packages_in("no block here").is_empty());
    }
}
