//! Per-peer grants.
//!
//! Each side keeps, for every paired peer, a [`GrantSet`]: what **this**
//! installation allows **that** peer to ask of it. Every incoming request is
//! checked against the local grant set of the sender before anything else
//! happens; an ungranted request is refused and audited. Nothing is granted by
//! being merely paired: the default set allows resource reports and nothing
//! else.
//!
//! | Capability          | On the hub (about a node)                              | On a node (about the hub)                        |
//! |---------------------|--------------------------------------------------------|--------------------------------------------------|
//! | `run_tasks`         | hub may lease tasks to the node; accepts its results   | hub may offer tasks to this node                 |
//! | `serve_inference`   | hub may send inference to the node; accepts its models | hub may send inference requests to this node     |
//! | `request_inference` | node may send inference requests to the hub            | (unused)                                         |
//! | `report_resources`  | hub accepts the node's resource reports                | this node sends resource reports to the hub      |
//! | `view_logs`         | (unused)                                               | hub may read this node's log tail                |
//! | `file_transfer`     | node may push files into the granted root on the hub   | hub may push files into the granted root here    |

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    RunTasks,
    ServeInference,
    RequestInference,
    ReportResources,
    ViewLogs,
    FileTransfer,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RunTasks => "run_tasks",
            Self::ServeInference => "serve_inference",
            Self::RequestInference => "request_inference",
            Self::ReportResources => "report_resources",
            Self::ViewLogs => "view_logs",
            Self::FileTransfer => "file_transfer",
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where and how much a peer may write on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileGrant {
    /// Incoming files are confined to this directory. It must exist.
    pub root: PathBuf,
    /// Largest single file accepted.
    pub max_file_bytes: u64,
    /// Whether an existing file may be replaced.
    #[serde(default)]
    pub allow_overwrite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrantSet {
    #[serde(default)]
    pub run_tasks: bool,
    #[serde(default)]
    pub serve_inference: bool,
    #[serde(default)]
    pub request_inference: bool,
    #[serde(default)]
    pub report_resources: bool,
    #[serde(default)]
    pub view_logs: bool,
    #[serde(default)]
    pub file_transfer: Option<FileGrant>,
}

impl Default for GrantSet {
    /// Minimal: resource reports only.
    fn default() -> Self {
        Self {
            run_tasks: false,
            serve_inference: false,
            request_inference: false,
            report_resources: true,
            view_logs: false,
            file_transfer: None,
        }
    }
}

impl GrantSet {
    /// Nothing at all, not even resource reports.
    pub fn none() -> Self {
        Self {
            report_resources: false,
            ..Self::default()
        }
    }

    pub fn allows(&self, capability: Capability) -> bool {
        match capability {
            Capability::RunTasks => self.run_tasks,
            Capability::ServeInference => self.serve_inference,
            Capability::RequestInference => self.request_inference,
            Capability::ReportResources => self.report_resources,
            Capability::ViewLogs => self.view_logs,
            Capability::FileTransfer => self.file_transfer.is_some(),
        }
    }

    pub fn with_run_tasks(mut self) -> Self {
        self.run_tasks = true;
        self
    }

    pub fn with_serve_inference(mut self) -> Self {
        self.serve_inference = true;
        self
    }

    pub fn with_request_inference(mut self) -> Self {
        self.request_inference = true;
        self
    }

    pub fn with_view_logs(mut self) -> Self {
        self.view_logs = true;
        self
    }

    pub fn with_file_transfer(mut self, grant: FileGrant) -> Self {
        self.file_transfer = Some(grant);
        self
    }

    /// Names of the granted capabilities, for audit records and the UI.
    pub fn granted(&self) -> Vec<Capability> {
        [
            Capability::RunTasks,
            Capability::ServeInference,
            Capability::RequestInference,
            Capability::ReportResources,
            Capability::ViewLogs,
            Capability::FileTransfer,
        ]
        .into_iter()
        .filter(|c| self.allows(*c))
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_grants_are_minimal() {
        let g = GrantSet::default();
        assert_eq!(g.granted(), vec![Capability::ReportResources]);
        assert!(GrantSet::none().granted().is_empty());
        // A record written by an older version without a field grants nothing extra.
        let parsed: GrantSet = serde_json::from_str("{}").unwrap();
        assert!(parsed.granted().is_empty());
    }
}
