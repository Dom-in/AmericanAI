//! What a tool declares about itself, and the permission vocabulary.

use aai_core::RiskLevel;
use aai_gateway::ToolSpec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::time::Duration;

/// Side-effect class. The runtime uses it to decide whether a call may be
/// repeated after a crash or model switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// Observes only; safe to repeat.
    Read,
    /// Changes workspace state.
    Write,
    /// Reaches outside the workspace (processes, network); cannot be assumed repeatable.
    External,
}

/// Where a tool's work actually happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecEnvironment {
    /// Inside the application process, confined to the workspace by path checks.
    Workspace,
    /// A child process started in the workspace directory inside a kill-on-close job.
    Process,
    /// Outbound network access.
    Network,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceLimits {
    /// Cap on the textual output returned to the agent; the gatekeeper truncates beyond it.
    pub max_output_bytes: usize,
    /// Cap on the serialized size of the call arguments.
    pub max_input_bytes: usize,
}

impl Default for ResourceLimits {
    fn default() -> Self {
        Self {
            max_output_bytes: 96 * 1024,
            max_input_bytes: 8 * 1024 * 1024,
        }
    }
}

/// Static declaration of a tool. Everything the gatekeeper enforces is read
/// from here (or from [`crate::Tool::assess`], which may only tighten it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolDescriptor {
    /// Unique, stable id such as `fs.read`. Lowercase `[a-z0-9_.]`.
    pub id: String,
    /// Human-readable name for UI.
    pub name: String,
    /// What the tool does, written for the model.
    pub description: String,
    /// JSON Schema (supported subset, see [`crate::schema`]) of the arguments object.
    pub input_schema: serde_json::Value,
    /// What the tool returns, written for the model.
    pub output_description: String,
    /// Permission string an employee must hold to call the tool at all.
    pub permission: String,
    pub environment: ExecEnvironment,
    /// Hard upper bound on one execution.
    #[serde(with = "duration_secs")]
    pub timeout: Duration,
    pub limits: ResourceLimits,
    /// Baseline risk; a specific call can be assessed higher, never lower.
    pub risk: RiskLevel,
    pub effect: Effect,
    pub version: String,
}

impl ToolDescriptor {
    /// Name shown to models. Provider APIs restrict tool names to
    /// `[A-Za-z0-9_-]`, so dots in the id become underscores (`fs.read` -> `fs_read`).
    pub fn model_name(&self) -> String {
        self.id.replace('.', "_")
    }

    /// The provider-neutral spec handed to a model.
    pub fn to_spec(&self) -> ToolSpec {
        let mut description = self.description.clone();
        if !self.output_description.is_empty() {
            description.push_str("\nReturns: ");
            description.push_str(&self.output_description);
        }
        ToolSpec {
            name: self.model_name(),
            description,
            input_schema: self.input_schema.clone(),
        }
    }
}

mod duration_secs {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::time::Duration;

    pub fn serialize<S: Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u64(d.as_secs())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
        Ok(Duration::from_secs(u64::deserialize(d)?))
    }
}

/// Permission strings used by the built-in tools.
///
/// Risk catalogue (product spec): **Low** = reading/searching/inspecting;
/// **Medium** = editing files, running builds/tests; **High** = deleting files,
/// unrestricted commands, installing software, network writes; **Critical** =
/// credential or permission changes.
pub mod perm {
    pub const FS_READ: &str = "fs.read";
    pub const FS_LIST: &str = "fs.list";
    pub const FS_SEARCH: &str = "fs.search";
    pub const FS_WRITE: &str = "fs.write";
    pub const FS_EDIT: &str = "fs.edit";
    pub const FS_DELETE: &str = "fs.delete";
    pub const FS_MOVE: &str = "fs.move";
    /// Read or change files on the sensitive deny list (.env, keys, credentials, .git internals).
    pub const FS_SENSITIVE: &str = "fs.sensitive";
    /// Run allowlisted developer commands.
    pub const SHELL_RUN: &str = "shell.run";
    /// Run commands outside the allowlist, arbitrary scripts, installs and publishes (High risk).
    pub const SHELL_UNRESTRICTED: &str = "shell.unrestricted";
    /// Run the cargo build/test/clippy/fmt convenience tools.
    pub const BUILD_CARGO: &str = "build.cargo";
    pub const HTTP_FETCH: &str = "http.fetch";
    /// Let http.fetch reach loopback, private and link-local addresses.
    pub const HTTP_LOCAL: &str = "http.local";
    pub const SYS_INSPECT: &str = "sys.inspect";
}

/// The permissions an employee has been granted. Matching is exact: there are
/// deliberately no wildcards, so granting `fs.read` can never imply `fs.sensitive`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PermissionSet(BTreeSet<String>);

impl PermissionSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn grant(&mut self, permission: impl Into<String>) -> &mut Self {
        self.0.insert(permission.into());
        self
    }

    pub fn revoke(&mut self, permission: &str) -> bool {
        self.0.remove(permission)
    }

    pub fn has(&self, permission: &str) -> bool {
        self.0.contains(permission)
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }
}

impl<S: Into<String>> FromIterator<S> for PermissionSet {
    fn from_iter<I: IntoIterator<Item = S>>(iter: I) -> Self {
        Self(iter.into_iter().map(Into::into).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_match_exactly() {
        let p: PermissionSet = [perm::FS_READ].into_iter().collect();
        assert!(p.has("fs.read"));
        assert!(!p.has("fs.sensitive"));
        assert!(!p.has("fs"));
        assert!(!p.has("fs.read "));
        let star: PermissionSet = ["*", "fs.*"].into_iter().collect();
        assert!(!star.has("fs.read"), "wildcards must not be interpreted");
    }
}
