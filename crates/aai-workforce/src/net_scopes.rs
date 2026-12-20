//! The network limit of each run's third-party package content (FG-13).
//!
//! [`crate::SkillPreparer`] records, on every activation, which third-party
//! skill packages it put into the run and the hosts the owner granted each
//! (see [`SkillContext::network_scope`](crate::SkillContext::network_scope)).
//! [`crate::RegistryTools`] attaches that to every tool call of the run, and
//! the approval path attaches it to a person-approved call, so the tool
//! layer's gatekeeper can enforce it (see [`aai_tools::NetworkScope`]).
//!
//! In memory only: the entry is rewritten at every activation and removed
//! when the run ends. A run with no entry carries no third-party package
//! content as far as this process knows.

use crate::skill_tools::{SKILLS_BEGIN, SkillContext};
use aai_core::CoreResult;
use aai_core::id::RunId;
use aai_runtime::Run;
use aai_tools::NetworkScope;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

/// Shared between the skills preparer (writer) and the tool executors (readers).
#[derive(Debug, Default)]
pub struct RunNetworkScopes {
    runs: RwLock<HashMap<RunId, Arc<NetworkScope>>>,
}

impl RunNetworkScopes {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record the run's scope; `None` removes any earlier one.
    pub fn set(&self, run: RunId, scope: Option<NetworkScope>) {
        let mut runs = match self.runs.write() {
            Ok(g) => g,
            // A panic while holding the lock cannot leave the map half-written
            // (insert and remove are single operations): keep using it.
            Err(poisoned) => poisoned.into_inner(),
        };
        match scope {
            Some(s) => {
                runs.insert(run, Arc::new(s));
            }
            None => {
                runs.remove(&run);
            }
        }
    }

    pub fn get(&self, run: RunId) -> Option<Arc<NetworkScope>> {
        let runs = match self.runs.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        runs.get(&run).cloned()
    }

    pub fn remove(&self, run: RunId) {
        self.set(run, None);
    }
}

impl SkillContext {
    /// The network limit this block puts on its run: `None` when no
    /// third-party package's skill is in it, otherwise the hosts the owner
    /// granted each such package (a package granted none adds nothing).
    pub fn network_scope(&self) -> Option<NetworkScope> {
        if self.network.is_empty() {
            return None;
        }
        Some(
            self.network
                .iter()
                .fold(NetworkScope::new(), |scope, (package, hosts)| {
                    scope.with_package(package.clone(), hosts)
                }),
        )
    }
}

/// The scope to record after the skills preparer ran for `run`. When the
/// block could not be built, the stored instructions may still carry an
/// earlier one; then nothing is known about its packages and the run gets
/// no network from its package content until the next activation works.
pub(crate) fn scope_after_prepare(
    run: &Run,
    applied: &CoreResult<SkillContext>,
) -> Option<NetworkScope> {
    match applied {
        Ok(ctx) => ctx.network_scope(),
        Err(_) if run.state.identity.instructions.contains(SKILLS_BEGIN) => Some(
            NetworkScope::closed("the run's installed skills could not be checked"),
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

    #[test]
    fn scopes_are_set_replaced_and_removed_per_run() {
        let scopes = RunNetworkScopes::new();
        let (a, b) = (RunId::new(), RunId::new());
        assert!(scopes.get(a).is_none());
        scopes.set(
            a,
            Some(NetworkScope::new().with_package("p", ["x.example"])),
        );
        scopes.set(b, Some(NetworkScope::closed("unknown")));
        assert_eq!(scopes.get(a).unwrap().packages(), ["p"]);
        assert!(scopes.get(b).unwrap().is_closed());
        scopes.set(
            a,
            Some(NetworkScope::new().with_package("q", ["y.example"])),
        );
        assert_eq!(scopes.get(a).unwrap().packages(), ["q"]);
        scopes.remove(a);
        assert!(scopes.get(a).is_none());
        assert!(scopes.get(b).is_some());
    }
}
