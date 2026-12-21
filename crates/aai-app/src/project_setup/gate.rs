//! Install pre-approvals in the tool gatekeeper.
//!
//! When the owner asks for a missing tool to be installed, they see and
//! approve one exact `winget` command for one employee (recorded and audited
//! as `PackageInstall`). [`InstallGrants`] sits in front of the grant policy:
//! a `shell.run` call by that employee with exactly those arguments, within
//! the pre-approval's window and for the first time, runs as a grant instead
//! of being held again. The gatekeeper still vets it first (permissions,
//! including `shell.unrestricted`, the schema, the emergency stop and the
//! company's approval policy), writes its audit row with the grant id, and
//! the fixed hard-refused list still wins. When it has run, PATH is
//! refreshed from the registry and the request is verified and closed.
//!
//! Anything else (another command, another employee, a second use, an
//! expired window) goes to the grant policy and the approval policy as usual.

use super::path_refresh::refresh_path;
use aai_core::RiskLevel;
use aai_projectkit::Prober;
use aai_projectkit::install::{InstallService, PreapprovalUse};
use aai_tools::{GrantAnswer, GrantCall, GrantCheck, GrantRefusal, ToolResult};
use async_trait::async_trait;
use chrono::Utc;
use std::sync::Arc;

/// Grant ids this layer hands out start with this; the rest is the install
/// request id.
pub(crate) const GRANT_PREFIX: &str = "install-preapproval:";

const SHELL_RUN: &str = "shell.run";

pub(crate) struct InstallGrants {
    inner: Arc<dyn GrantCheck>,
    install: InstallService,
    prober: Arc<dyn Prober>,
}

impl InstallGrants {
    pub(crate) fn new(
        inner: Arc<dyn GrantCheck>,
        install: InstallService,
        prober: Arc<dyn Prober>,
    ) -> Self {
        Self {
            inner,
            install,
            prober,
        }
    }
}

/// The install request a grant id stands for, if this layer issued it.
fn request_of(grant_id: &str) -> Option<uuid::Uuid> {
    grant_id
        .strip_prefix(GRANT_PREFIX)
        .and_then(|id| uuid::Uuid::parse_str(id).ok())
}

/// The command's exit code as the shell tool reports it; `None` when the
/// call failed before or without one (not found, killed, timed out).
fn exit_code_of(result: &ToolResult) -> Option<i32> {
    result
        .data
        .get("exit_code")
        .and_then(serde_json::Value::as_i64)
        .and_then(|c| i32::try_from(c).ok())
}

#[async_trait]
impl GrantCheck for InstallGrants {
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        if let Some(reason) = self.inner.hard_refusal(call) {
            return Ok(GrantAnswer::Refused {
                kind: GrantRefusal::HardRefused,
                reason,
            });
        }
        // The gatekeeper never lets a grant cover a critical call, so a
        // pre-approval is not used up on one.
        if call.tool != SHELL_RUN || call.risk == RiskLevel::Critical {
            return self.inner.check(call).await;
        }
        let expired = match self
            .install
            .use_preapproval(call.employee, &call.arguments, Utc::now())
            .await
        {
            Ok(PreapprovalUse::Approved(rec)) => {
                tracing::info!(request = %rec.id, prereq = %rec.prereq_id, employee = %call.employee, "running a pre-approved install command");
                return Ok(GrantAnswer::Allowed {
                    grant_id: format!("{GRANT_PREFIX}{}", rec.id),
                });
            }
            Ok(PreapprovalUse::Expired(why)) => Some(why),
            Ok(PreapprovalUse::None) => None,
            Err(e) => {
                // Not covered: the grant and approval policies decide.
                tracing::error!(error = %e, "install pre-approvals could not be checked");
                None
            }
        };
        let answer = self.inner.check(call).await?;
        Ok(match (answer, expired) {
            (GrantAnswer::NeedsHuman { .. }, Some(why)) => GrantAnswer::NeedsHuman { reason: why },
            (answer, _) => answer,
        })
    }

    /// An unused install pre-approval is not told: it stands for one exact
    /// command, once, and asking for it would use it up.
    async fn look(&self, call: &GrantCall) -> Result<GrantAnswer, String> {
        self.inner.look(call).await
    }

    fn hard_refusal(&self, call: &GrantCall) -> Option<String> {
        self.inner.hard_refusal(call)
    }

    async fn run_ended(&self, run: aai_core::id::RunId) {
        self.inner.run_ended(run).await;
    }

    async fn call_finished(&self, grant_id: &str, result: &ToolResult) {
        let Some(request) = request_of(grant_id) else {
            return self.inner.call_finished(grant_id, result).await;
        };
        let exit_code = exit_code_of(result);
        if exit_code == Some(0)
            && let Err(e) = refresh_path().await
        {
            tracing::warn!(error = %e, "PATH could not be refreshed after an install; the check may ask for a restart");
        }
        let output = match &result.error {
            Some(err) if exit_code.is_none() => format!("{}\n{}", err.message, result.content),
            _ => result.content.clone(),
        };
        match self
            .install
            .complete(
                request,
                exit_code,
                &output,
                self.prober.as_ref(),
                Utc::now(),
            )
            .await
        {
            Ok(rec) => {
                tracing::info!(request = %request, state = ?rec.state, "pre-approved install finished")
            }
            Err(e) => {
                tracing::error!(request = %request, error = %e, "the install result could not be recorded")
            }
        }
    }
}

/// The prober the app uses, shared by the services and the gatekeeper so a
/// replacement (tests script one) reaches both.
pub struct ProberSlot(std::sync::RwLock<Arc<dyn Prober>>);

impl ProberSlot {
    pub(crate) fn new(prober: Arc<dyn Prober>) -> Self {
        Self(std::sync::RwLock::new(prober))
    }

    /// Replace the prober for every holder of this slot.
    pub fn set(&self, prober: Arc<dyn Prober>) {
        // A poisoned lock still holds a valid prober; take it over.
        *self.0.write().unwrap_or_else(|p| p.into_inner()) = prober;
    }

    fn current(&self) -> Arc<dyn Prober> {
        self.0.read().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

#[async_trait]
impl Prober for ProberSlot {
    async fn probe(
        &self,
        program: &'static str,
        args: &'static [&'static str],
    ) -> aai_projectkit::prereq::ProbeOutcome {
        let prober = self.current();
        prober.probe(program, args).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ids_this_layer_issued_are_requests() {
        let id = uuid::Uuid::new_v4();
        assert_eq!(request_of(&format!("{GRANT_PREFIX}{id}")), Some(id));
        assert_eq!(request_of(&id.to_string()), None);
        assert_eq!(request_of(&format!("{GRANT_PREFIX}not-a-uuid")), None);
    }
}
