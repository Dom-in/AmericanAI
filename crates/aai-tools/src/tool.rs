//! The trait every tool implements.

use crate::context::ToolContext;
use crate::descriptor::{Effect, ExecEnvironment, ToolDescriptor};
use crate::error::ToolError;
use crate::netscope::NetTargets;
use crate::outgoing::Outgoing;
use crate::output::ToolOutput;
use aai_core::RiskLevel;
use async_trait::async_trait;

/// Call-specific facts a tool reports to the gatekeeper *before* running.
///
/// The gatekeeper combines this with the static descriptor: the effective risk
/// is the higher of the two, and every extra permission must also be held.
/// A tool can therefore make a particular call stricter, never laxer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallAssessment {
    pub risk: RiskLevel,
    /// Permissions required for this call in addition to the descriptor's.
    pub extra_permissions: Vec<String>,
    /// One-line, human-readable description of the action for approvals and
    /// audit. Must not contain secrets or file contents.
    pub summary: String,
}

/// A capability an AI employee can use. Implementations do the work only;
/// permissions, approvals, timeouts, audit and truncation are enforced by
/// [`crate::ToolRegistry::invoke`], which is the only intended caller of `execute`.
#[async_trait]
pub trait Tool: Send + Sync + 'static {
    fn descriptor(&self) -> &ToolDescriptor;

    /// Inspect already schema-validated arguments and report the call's real
    /// risk and extra permission needs. Returning an error refuses the call.
    /// Must be cheap and free of side effects.
    fn assess(
        &self,
        _ctx: &ToolContext,
        _args: &serde_json::Value,
    ) -> Result<CallAssessment, ToolError> {
        let d = self.descriptor();
        Ok(CallAssessment {
            risk: d.risk,
            extra_permissions: Vec::new(),
            summary: d.id.clone(),
        })
    }

    /// Whether this particular call must be held for a person even when the
    /// company's [`aai_core::ApprovalPolicy`] would let it run (for example
    /// `AllowWithinLimits`). Used for tools whose own configuration demands a
    /// per-call approval, such as an MCP tool the owner marked "requires
    /// approval". It can only make a call stricter: a policy denial or the
    /// emergency stop still refuses the call. Called after [`Tool::assess`]
    /// succeeded; must be cheap and free of side effects.
    fn requires_approval(&self, _ctx: &ToolContext, _args: &serde_json::Value) -> bool {
        false
    }

    /// Names of the top-level arguments that are text for other people to read
    /// (a pull request description, a comment, a message). A person approving
    /// a held call may change these, and only these ([`crate::draft`]); never
    /// name an argument that says where the text goes or what is done.
    fn outgoing_text(&self) -> Vec<String> {
        Vec::new()
    }

    /// Where this call will connect, for the network allowlist of the run's
    /// third-party packages ([`crate::NetworkScope`]). The default says
    /// "unknown" for tools that run in [`ExecEnvironment::Network`], so a
    /// network tool that does not report its destinations needs a person
    /// whenever a package limit applies, and "none" for every other tool.
    /// A tool that reports URLs must also check every redirect hop with
    /// [`crate::NetworkScope::check_url`]. Called after [`Tool::assess`]
    /// succeeded; must be cheap and free of side effects.
    fn network_targets(&self, _ctx: &ToolContext, _args: &serde_json::Value) -> NetTargets {
        if self.descriptor().environment == ExecEnvironment::Network {
            NetTargets::Unknown
        } else {
            NetTargets::None
        }
    }

    /// Whether a call can carry data off this computer, and is therefore
    /// checked for secrets first ([`crate::outgoing`]). The default says so
    /// for everything that uses the network and for programs with effects
    /// outside the workspace.
    fn sends_out(&self, _args: &serde_json::Value) -> bool {
        let d = self.descriptor();
        match d.environment {
            ExecEnvironment::Network => true,
            ExecEnvironment::Process => d.effect == Effect::External,
            _ => false,
        }
    }

    /// Where this call sends its arguments, and what it sends besides them.
    /// The arguments themselves are always checked. May read, must change
    /// nothing. An error refuses the call: what cannot be checked does not
    /// leave.
    async fn outgoing(
        &self,
        ctx: &ToolContext,
        args: &serde_json::Value,
    ) -> Result<Outgoing, ToolError> {
        // A tool that cannot say where it goes is named instead.
        let targets = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.network_targets(ctx, args)
        }));
        let host = match targets {
            Ok(NetTargets::Urls(urls)) => {
                urls.iter().find_map(|u| u.host_str().map(str::to_string))
            }
            _ => None,
        };
        Ok(Outgoing {
            destination: host.or_else(|| Some(self.descriptor().name.clone())),
            ..Outgoing::default()
        })
    }

    /// Whether this call is destructive (deletes a folder tree or many files,
    /// discards uncommitted work, force-pushes, drops data, formats). Such a
    /// call always waits for a person's one-time approval, even when a
    /// standing or run grant or the approval policy would let it run, and the
    /// files it names are snapshotted before it runs ([`crate::destructive`]).
    /// It can only make a call stricter. Called after [`Tool::assess`]
    /// succeeded; must be cheap and free of side effects.
    fn destructive(
        &self,
        _ctx: &ToolContext,
        _args: &serde_json::Value,
    ) -> Option<crate::destructive::Destructive> {
        None
    }

    /// Do the work. Arguments have been validated against the descriptor's schema.
    async fn execute(
        &self,
        ctx: &ToolContext,
        args: serde_json::Value,
    ) -> Result<ToolOutput, ToolError>;
}
