//! Doing a task for the main computer.
//!
//! The computer that does the work decides everything about it. Its owner
//! allows it per linked computer (off by default) and picks **one folder**,
//! whether files may be changed there, the AI model, and separately whether a
//! paid account may be used, with a monthly limit. The work is an ordinary
//! task of a company made for it here, so this computer's own approvals,
//! spending caps, undo copies, history and emergency stop apply to it.
//!
//! * Every task waits for a yes from a person **here**, or for a limited time
//!   they allowed here. Nothing a peer sends can answer: the answer needs a
//!   signed-in person ([`AppCore::bridge_work_answer`]) and no message of the
//!   protocol reaches it. The title and text of a task are data.
//! * The employee has the file tools of that folder and nothing else: no
//!   programs, no web, no git. A program is not held inside a folder, so
//!   there is no switch for it. If the owner gives that employee more, or
//!   another AI than allowed, tasks are refused until it is set up again.
//! * It stops when the main computer takes the task back, when the permission,
//!   the allowed time or the link ends, on either emergency stop, and with
//!   this app: a task never goes on by itself after a restart.
//!
//! [`run`] is the Bridge's `TaskExecutor`, [`setup`] what the owner allows,
//! [`hand_over`] the main computer's side.

mod folder;
mod hand_over;
mod run;
mod setup;
mod store;

pub use hand_over::{HandOver, HandOverStage};
pub use setup::{WorkModel, WorkRules, WorkSetup};
pub use store::{RequestState, WorkRequest};

/// Names one task from a main computer.
pub use aai_bridge::protocol::LeaseId as RequestId;

pub(super) use run::WorkForMain;
pub(super) use store::Requests;

use super::*;
use crate::AppCore;
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_security::{Action, Actor, Decision, Resource};
use aai_storage::Db;
use aai_workforce::CompanyFolders;
use chrono::{DateTime, Utc};
use std::path::{Path, PathBuf};

const SETTING: &str = "bridge_work";
/// Only looking.
const READ_TOOLS: [&str; 2] = ["fs.read", "code.search"];
const WRITE_TOOL: &str = "fs.write";

/// What the owner allowed, as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Allowed {
    main: DeviceId,
    company: CompanyId,
    employee: EmployeeId,
    folder: PathBuf,
    change_files: bool,
    account_id: aai_core::id::AccountId,
    model_id: String,
    paid: bool,
    monthly_limit_cents: Option<i64>,
    /// Tasks start without asking until then.
    #[serde(default)]
    until: Option<DateTime<Utc>>,
}

impl Allowed {
    fn tools(&self) -> Vec<String> {
        tools(self.change_files)
    }

    fn without_asking(&self) -> bool {
        self.until.is_some_and(|t| t > Utc::now())
    }
}

fn tools(change_files: bool) -> Vec<String> {
    let mut tools: Vec<String> = READ_TOOLS.iter().map(|t| (*t).to_string()).collect();
    if change_files {
        tools.push(WRITE_TOOL.into());
    }
    tools
}

/// The company folders as the owner left them. A chosen folder that is gone
/// is logged; work in it then fails instead of happening somewhere else.
pub(crate) async fn company_folders(
    db: &Db,
    workspaces: &Path,
    undo: &aai_undo::Undo,
) -> CoreResult<CompanyFolders> {
    let folders = CompanyFolders::from(workspaces.to_path_buf());
    if let Some(allowed) = db.settings().get::<Allowed>(SETTING).await? {
        if let Err(e) = undo.roots().add(&allowed.folder) {
            tracing::warn!(error = %e, "the folder for work from a linked computer is not there");
        }
        folders.choose(allowed.company, allowed.folder);
    }
    Ok(folders)
}

impl AppCore {
    async fn work_allowed(&self) -> CoreResult<Option<Allowed>> {
        Ok(self.db.settings().get(SETTING).await?)
    }

    /// The terms for `main`, for the page.
    pub(super) async fn work_setup_for(
        &self,
        main: Option<DeviceId>,
    ) -> CoreResult<Option<WorkSetup>> {
        let allowed = self.work_allowed().await?;
        Ok(allowed.filter(|a| Some(a.main) == main).map(Into::into))
    }

    /// Whether `actor` may see the company that does this work. A plain
    /// question: the page asks it again and again, so a no is not audited.
    pub(super) async fn may_see_work(&self, actor: &Actor) -> CoreResult<bool> {
        let Some(allowed) = self.work_allowed().await? else {
            return Ok(false);
        };
        let company = Resource::Company(allowed.company);
        let seen = self
            .security
            .authorize(actor, Action::CompanyView, &company)
            .await?;
        Ok(seen == Decision::Allow)
    }

    async fn save_work_allowed(&self, allowed: &Allowed) -> CoreResult<()> {
        Ok(self.db.settings().set(SETTING, allowed).await?)
    }

    /// What `main` may have done here now; the reason when it may not.
    async fn work_allowed_for(&self, main: DeviceId) -> CoreResult<Allowed> {
        let refused = |why: &str| Err(CoreError::PermissionDenied(why.into()));
        let peer = self.bridge_peers().get(main).await?;
        if !peer.is_some_and(|p| p.is_trusted() && p.grants.run_tasks) {
            return refused("the owner of that computer does not allow tasks");
        }
        let Some(allowed) = self.work_allowed().await?.filter(|a| a.main == main) else {
            return refused("tasks are not set up on that computer");
        };
        // The owner can edit that employee like any other. What they may do
        // for the other computer stays what was chosen for it.
        let changed = "its settings for this work were changed; its owner has to set it up again";
        let Ok(employee) = self.org.get_employee(allowed.employee).await else {
            return refused(changed);
        };
        let has = self.org.effective_tools(allowed.employee).await?;
        let wanted = allowed.tools();
        let same_tools = has.len() == wanted.len() && wanted.iter().all(|t| has.contains(t));
        let own_ai = allowed.paid || employee.profile.model_policy.allow_local_only;
        let same_model = self.works_with_chosen_model(&allowed).await?;
        let other_app = self.ext_agent_staffing(allowed.employee).await?.is_some();
        if employee.company_id != allowed.company
            || !same_tools
            || !own_ai
            || !same_model
            || other_app
        {
            return refused(changed);
        }
        if !allowed.folder.is_dir() {
            return refused("the folder chosen for this work is not there");
        }
        Ok(allowed)
    }
}
