//! Helper apps (Claude Code, Codex CLI, Git): install or update one after
//! the signed-in owner clicked, and say when a newer version is published.
//!
//! Unlike [`crate::install`], which hands a missing project tool to an
//! employee, this needs no company or employee, so it works in first run.
//! The app runs winget itself, with fixed arguments for a fixed package.
//! Nothing here starts by itself, and nothing is ever updated silently.

mod catalogue;
mod host;
mod service;
mod version;

pub use catalogue::{HELPER_APPS, HelperApp, helper_app};
pub use host::{HelperHost, HostRun};
pub use service::{HelperService, PendingJob};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperAction {
    Install,
    Update,
}

/// How an installed app got on this computer, told from its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstalledVia {
    Winget,
    Npm,
    /// The publisher's own installer, which keeps the app up to date.
    Publisher,
    /// A normal installer, for this user only.
    User,
    /// Installed for everyone: changing it needs administrator rights.
    AllUsers,
    Other,
}

/// Who installs an update of an installed app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateRoute {
    /// A button here.
    Here,
    /// The app updates itself.
    Itself,
    /// Needs administrator rights, which AmericanAI does not use.
    NeedsAdmin,
    /// It was installed another way; update it the same way.
    Elsewhere,
}

impl InstalledVia {
    pub fn update_route(self) -> UpdateRoute {
        match self {
            Self::Winget | Self::User => UpdateRoute::Here,
            Self::Publisher => UpdateRoute::Itself,
            Self::AllUsers => UpdateRoute::NeedsAdmin,
            Self::Npm | Self::Other => UpdateRoute::Elsewhere,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstalledApp {
    /// `None`: it is there but its version could not be read.
    pub version: Option<String>,
    pub path: PathBuf,
    pub via: InstalledVia,
    pub update_route: UpdateRoute,
    /// Why the version is unknown.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UpdateState {
    /// Not checked since the app started, or the check failed.
    Unknown { problem: Option<String> },
    UpToDate {
        version: String,
        checked_at: DateTime<Utc>,
    },
    Available {
        from: String,
        to: String,
        checked_at: DateTime<Utc>,
    },
}

/// Exactly what one click runs, and what to send back to agree to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HelperOffer {
    pub action: HelperAction,
    pub command: String,
    pub consent: String,
}

/// Why a job did not succeed. The screen has its own words for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperFailure {
    ChecksumMismatch,
    NoNetwork,
    InUse,
    DeclinedInInstaller,
    BlockedByPolicy,
    RestartNeeded,
    NoUpdateFound,
    TimedOut,
    /// winget reported success, but the program cannot be found or run.
    NotWorking,
    /// winget reported success, but the old version is still there.
    VersionUnchanged,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperJobState {
    /// winget is downloading, checking and installing. It reports no usable
    /// progress, so none is shown.
    Running,
    /// Starting the program to see whether it works.
    Checking,
    Done,
    Failed,
    Cancelled,
}

impl HelperJobState {
    pub fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HelperJob {
    pub id: uuid::Uuid,
    pub app_id: &'static str,
    pub action: HelperAction,
    pub state: HelperJobState,
    /// The version found afterwards.
    pub version: Option<String>,
    pub failure: Option<HelperFailure>,
    /// What winget or the program said, for "Show details".
    pub details: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// One helper app as its card shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HelperAppView {
    pub id: &'static str,
    pub name: &'static str,
    pub publisher: &'static str,
    pub package: &'static str,
    pub download_host: &'static str,
    pub official_url: &'static str,
    pub terms_url: &'static str,
    pub left_out: &'static [&'static str],
    pub may_ask_admin: bool,
    /// Without winget only the publisher's page can be offered.
    pub winget_available: bool,
    pub installed: Option<InstalledApp>,
    pub update: UpdateState,
    /// The one thing a click can do now, if any.
    pub offer: Option<HelperOffer>,
    /// The latest job since the app started.
    pub job: Option<HelperJob>,
}
