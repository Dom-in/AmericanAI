//! Helper apps: the programs AmericanAI and its employees use (Claude Code,
//! Codex CLI, Git, and the project tools of [`crate::install`]). Install or
//! update one after the signed-in owner clicked, and say when a newer version
//! is published.
//!
//! Unlike [`crate::install`], which hands a missing project tool to an
//! employee, this needs no company or employee, so it works in first run.
//! The app runs winget itself, with fixed arguments for a fixed package.
//! Nothing here starts by itself, and nothing is ever updated silently.
//!
//! A program installed for everyone on the computer is updated the same way,
//! by winget running as the user. Its installer then asks Windows for
//! administrator permission, and the owner answers Windows. AmericanAI never
//! sees, answers or avoids that question; "No" is a cancelled update. Started
//! as administrator itself, AmericanAI offers no such update, because Windows
//! would then ask nothing.
//!
//! An installer that already has administrator rights cannot be stopped from
//! here. After Stop or a time-out the job therefore goes on until that
//! installer is gone, and work that may use the program waits for the job.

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

/// Whom a copy is installed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// This Windows user.
    User,
    /// Everyone on the computer: Windows asks for administrator permission.
    Everyone,
}

/// Who installs an update of an installed app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateRoute {
    /// A button here.
    Here,
    /// A button here, and then Windows asks for administrator permission.
    HereAskingWindows,
    /// The app updates itself.
    Itself,
    /// Installed for everyone, in a way winget does not know or cannot
    /// update without running as administrator itself.
    NeedsAdmin,
    /// Not while AmericanAI itself runs as administrator.
    StartNormally,
    /// It was installed another way; update it the same way.
    Elsewhere,
}

impl UpdateRoute {
    /// Whose copy an update from here replaces; `None` when there is no
    /// update from here.
    pub fn scope(self) -> Option<Scope> {
        match self {
            Self::Here => Some(Scope::User),
            Self::HereAskingWindows => Some(Scope::Everyone),
            Self::Itself | Self::NeedsAdmin | Self::StartNormally | Self::Elsewhere => None,
        }
    }
}

/// What winget says about the installed copy, once it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Known {
    NotAsked,
    /// winget has no such package installed.
    No,
    As(Scope),
}

fn update_route(app: &HelperApp, via: InstalledVia, winget: Known) -> UpdateRoute {
    match (via, winget) {
        (InstalledVia::Publisher, _) => UpdateRoute::Itself,
        (InstalledVia::Winget, _) => UpdateRoute::Here,
        (InstalledVia::User, Known::NotAsked | Known::As(Scope::User)) => UpdateRoute::Here,
        (InstalledVia::AllUsers, Known::As(Scope::Everyone)) if app.elevates_itself => {
            UpdateRoute::HereAskingWindows
        }
        (InstalledVia::AllUsers, _) => UpdateRoute::NeedsAdmin,
        (InstalledVia::User | InstalledVia::Npm | InstalledVia::Other, _) => UpdateRoute::Elsewhere,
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
    /// `Everyone`: Windows asks for administrator permission after the click.
    pub scope: Scope,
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
    /// Windows is installing something else.
    AnotherInstall,
    /// "No" to a question of Windows or of the installer. For a copy
    /// installed for everyone this is a cancelled job, not a failed one.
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
    /// Stopped or timed out, but an installer that Windows gave administrator
    /// rights may still be replacing files.
    Finishing,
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
    /// `Everyone`: once Windows started the installer with administrator
    /// rights, stopping here cannot be relied on to stop it.
    pub scope: Scope,
    pub state: HelperJobState,
    /// The version found afterwards. Also set on a stopped job whose
    /// installer finished all the same.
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
    /// Whom Windows names as the publisher when it asks for permission.
    pub signer: Option<&'static str>,
    /// Without winget only the publisher's page can be offered.
    pub winget_available: bool,
    pub installed: Option<InstalledApp>,
    pub update: UpdateState,
    /// The one thing a click can do now, if any.
    pub offer: Option<HelperOffer>,
    /// The latest job since the app started.
    pub job: Option<HelperJob>,
}
