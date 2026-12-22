//! Automations started by GitHub: a new issue, a label, or a review comment
//! on a connected repository.
//!
//! The app polls like CI watch does, through the same read-only client
//! ([`aai_ciwatch::GitHubApi`]: GET only, conditional requests, typed rate
//! limits). Nothing listens for requests from outside.
//!
//! Such an automation is an ordinary workflow with an event trigger, so the
//! emergency stop, run caps, the risk gate, approvals and the run history
//! apply as to any other. What is added here:
//!
//! * **Who may start it.** A required list of GitHub logins, resolved to
//!   numeric user ids when the automation is created and matched by id. For a
//!   label it is the person who added the label, not the author of the issue.
//! * **One automation only.** An event is delivered to the automation it was
//!   polled for (`AutomationService::on_signal_for`), never broadcast, so it
//!   cannot reach another company's automations.
//! * **Text is data.** Titles and bodies reach a run only in
//!   `payload.content`: secrets redacted, cut to a fixed length and inside
//!   `fence_untrusted`. The event summary names only the repository, the
//!   number, the login and the owner's own label.
//! * **No backlog.** The first check after switching on only notes where to
//!   start. Later checks look back at most [`LOOK_BACK_HOURS`].

mod parse;
mod poll;
mod store;

pub use poll::GitHubTick;
pub use store::{GitHubItemOutcome, GitHubItemView};

use super::{automation_action, automation_resource};
use crate::AppCore;
use crate::repos::ci_err;
use aai_automation::hooks::{
    DEFAULT_HOOK_RUNS_PER_DAY, DEFAULT_HOOK_RUNS_PER_HOUR, HookAction, MAX_HOOK_NAME,
    MAX_HOOK_RUNS_PER_HOUR,
};
use aai_automation::{ActionCall, Condition, Step, Trigger, Workflow, WorkflowId, WorkflowSpec};
use aai_ciwatch::{CiError, ClientFactory, Fetched, GitHubApi};
use aai_core::id::{CompanyId, EmployeeId};
use aai_core::{CoreError, CoreResult};
use aai_git::{ConnectedRepo, RepoStore, RepositoryId};
use aai_security::Actor;
use aai_storage::sqlx::SqlitePool;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use store::{Person, Watch, WatchStore};

/// Every GitHub trigger topic starts with this.
const TOPIC_PREFIX: &str = "github.watch.";
/// A check never looks further back than this.
pub const LOOK_BACK_HOURS: i64 = 24;
/// People on one automation's list.
pub const MAX_PEOPLE: usize = 20;
/// Automations started by GitHub, all together.
pub const MAX_WATCHES: usize = 50;
const MAX_LABEL: usize = 50;
const MAX_INSTRUCTIONS: usize = 4000;

/// What happens on GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitHubEvent {
    /// An issue (not a pull request) was opened.
    IssueOpened,
    /// A given label was added to an issue or pull request.
    LabelAdded,
    /// Someone commented on a line of a pull request.
    ReviewComment,
}

impl GitHubEvent {
    pub const ALL: [Self; 3] = [Self::IssueOpened, Self::LabelAdded, Self::ReviewComment];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::IssueOpened => "issue_opened",
            Self::LabelAdded => "label_added",
            Self::ReviewComment => "review_comment",
        }
    }

    fn topic(self) -> String {
        format!("{TOPIC_PREFIX}{}", self.as_str())
    }

    fn trigger(self) -> Trigger {
        Trigger::Event {
            kinds: Vec::new(),
            topics: vec![self.topic()],
            filter: Condition::always(),
        }
    }

    /// Which GitHub event a trigger waits for, if it is one of these.
    pub fn of(trigger: &Trigger) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.trigger() == *trigger)
    }

    pub(crate) fn summary(self) -> &'static str {
        match self {
            Self::IssueOpened => "When an issue is opened on GitHub",
            Self::LabelAdded => "When a label is added on GitHub",
            Self::ReviewComment => "When a review comment is written on GitHub",
        }
    }
}

/// What the automation does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GitHubAction {
    Notify,
    /// Create a task with the owner's instructions and the fenced GitHub text.
    CreateTask {
        instructions: String,
        #[serde(default)]
        assignee_id: Option<EmployeeId>,
    },
    StartAutomation {
        workflow_id: WorkflowId,
    },
}

/// The owner's form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitHubWatchSpec {
    pub name: String,
    #[serde(default)]
    pub company: Option<CompanyId>,
    pub repository_id: RepositoryId,
    pub event: GitHubEvent,
    /// Required for `label_added`.
    #[serde(default)]
    pub label: Option<String>,
    /// GitHub logins whose events count. Never empty.
    pub people: Vec<String>,
    pub action: GitHubAction,
    #[serde(default)]
    pub max_runs_per_hour: Option<u32>,
}

/// How one GitHub automation is doing, for the Automations screen.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitHubWatchView {
    pub workflow_id: WorkflowId,
    pub repository_id: RepositoryId,
    pub repository: String,
    pub event: GitHubEvent,
    pub label: Option<String>,
    pub people: Vec<String>,
    /// The first check was made; what happens from here on counts.
    pub watching: bool,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub next_check_at: Option<DateTime<Utc>>,
    pub rate_limited_until: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    /// Newest first.
    pub recent: Vec<GitHubItemView>,
}

/// Storage, GitHub clients and the "one check at a time" lock.
#[derive(Clone)]
pub(crate) struct GitHubWatches {
    store: WatchStore,
    repos: RepoStore,
    pub(super) clients: Arc<dyn ClientFactory>,
    running: Arc<tokio::sync::Mutex<()>>,
}

impl GitHubWatches {
    pub(crate) fn new(pool: SqlitePool, clients: Arc<dyn ClientFactory>) -> Self {
        Self {
            store: WatchStore::new(pool.clone()),
            repos: RepoStore::new(pool),
            clients,
            running: Arc::default(),
        }
    }

    /// Automations that still have a repository to look at.
    pub(crate) async fn watched(&self) -> CoreResult<HashSet<WorkflowId>> {
        let all = self.store.all().await?;
        Ok(all.into_iter().map(|w| w.workflow_id).collect())
    }
}

/// A GitHub login: letters, digits, `-` and `_`, with an optional `[bot]`.
fn clean_login(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let login = trimmed.strip_prefix('@').unwrap_or(trimmed);
    let name = login.strip_suffix("[bot]").unwrap_or(login);
    let ok = !name.is_empty()
        && name.len() <= 60
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(login.to_string())
    } else {
        Err(format!("\"{raw}\" is not a GitHub user name"))
    }
}

impl GitHubWatchSpec {
    fn logins(&self) -> Result<Vec<String>, String> {
        let mut out: Vec<String> = Vec::new();
        for raw in self.people.iter().filter(|p| !p.trim().is_empty()) {
            let login = clean_login(raw)?;
            if !out.iter().any(|l| l.eq_ignore_ascii_case(&login)) {
                out.push(login);
            }
        }
        if out.is_empty() {
            return Err("name at least one GitHub user who may start this automation".into());
        }
        if out.len() > MAX_PEOPLE {
            return Err(format!("at most {MAX_PEOPLE} GitHub users can be listed"));
        }
        Ok(out)
    }

    fn clean_label(&self) -> Result<Option<String>, String> {
        if self.event != GitHubEvent::LabelAdded {
            return Ok(None);
        }
        let label = self.label.as_deref().map(str::trim).unwrap_or_default();
        if label.is_empty() {
            return Err("name the label".into());
        }
        if label.chars().count() > MAX_LABEL || label.chars().any(char::is_control) {
            return Err(format!("a label has at most {MAX_LABEL} characters"));
        }
        Ok(Some(label.to_string()))
    }

    /// The workflow, switched off.
    fn to_workflow(&self) -> Result<WorkflowSpec, String> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > MAX_HOOK_NAME {
            return Err(format!(
                "an automation needs a name of at most {MAX_HOOK_NAME} characters"
            ));
        }
        let per_hour = self.max_runs_per_hour.unwrap_or(DEFAULT_HOOK_RUNS_PER_HOUR);
        if per_hour == 0 || per_hour > MAX_HOOK_RUNS_PER_HOUR {
            return Err(format!(
                "an automation may run between 1 and {MAX_HOOK_RUNS_PER_HOUR} times per hour"
            ));
        }
        let call = self.call()?;
        let step = Step::action("act", call.kind, call.params).named(name);
        let mut spec = WorkflowSpec::new(name, self.event.trigger(), vec![step]);
        spec.company = self.company;
        spec.description = format!("{}.", self.event.summary());
        spec.enabled = false;
        spec.max_runs_per_hour = Some(per_hour);
        spec.max_runs_per_day = Some(DEFAULT_HOOK_RUNS_PER_DAY.max(per_hour));
        Ok(spec)
    }

    fn call(&self) -> Result<ActionCall, String> {
        let (instructions, assignee) = match &self.action {
            GitHubAction::Notify => {
                return Ok(HookAction::Notify {
                    title: "{{ trigger.event.summary }}".into(),
                    body: Some("{{ trigger.payload.url? }}".into()),
                }
                .call());
            }
            GitHubAction::StartAutomation { workflow_id } => {
                return Ok(HookAction::StartAutomation {
                    workflow_id: *workflow_id,
                }
                .call());
            }
            GitHubAction::CreateTask {
                instructions,
                assignee_id,
            } => (instructions.trim(), assignee_id),
        };
        if instructions.is_empty() || instructions.chars().count() > MAX_INSTRUCTIONS {
            return Err(format!(
                "say what should be done (at most {MAX_INSTRUCTIONS} characters)"
            ));
        }
        if self.company.is_none() {
            return Err("a task belongs to a company; choose one".into());
        }
        Ok(ActionCall {
            kind: "task.create".into(),
            params: json!({
                "title": "{{ trigger.event.summary }}",
                "description": format!("{instructions}\n\n{{{{ trigger.payload.content }}}}"),
                "assignee_id": assignee,
                "status": if assignee.is_some() { "ready" } else { "backlog" },
                "source_url": "{{ trigger.payload.url? }}",
            }),
        })
    }
}

/// Look a login up on GitHub: its numeric id is what events are matched by.
async fn resolve_person(api: &dyn GitHubApi, login: &str) -> CoreResult<Person> {
    let path = format!("/users/{}", aai_ciwatch::api::enc(login));
    let user = match api.get_json(&path, None).await {
        Ok(Fetched::Fresh { json, .. }) => json,
        Ok(Fetched::NotModified) => Value::Null,
        Err(CiError::NotFound(_)) => {
            return Err(CoreError::Invalid(format!(
                "GitHub has no user named \"{login}\""
            )));
        }
        Err(e) => return Err(ci_err(e)),
    };
    if user["type"].as_str() == Some("Organization") {
        return Err(CoreError::Invalid(format!(
            "\"{login}\" is an organisation; name the people"
        )));
    }
    match (user["id"].as_i64(), user["login"].as_str()) {
        (Some(id), Some(found)) if found.eq_ignore_ascii_case(login) => Ok(Person {
            login: found.to_string(),
            id,
        }),
        _ => Err(CoreError::Provider(format!(
            "GitHub did not return the user \"{login}\""
        ))),
    }
}

impl AppCore {
    /// A repository that belongs to a company may only start that company's
    /// automations, and one nobody was chosen for starts none of a company's.
    /// Asked on creation and before every check.
    async fn github_repo_for(
        &self,
        repo: RepositoryId,
        company: Option<CompanyId>,
    ) -> CoreResult<ConnectedRepo> {
        let r = self
            .repos
            .github
            .repos
            .get(repo)
            .await?
            .ok_or_else(|| CoreError::not_found("repository", repo.to_string()))?;
        match (r.company_id, company) {
            (Some(owner), c) if c != Some(owner) && (c.is_some() || r.project_id.is_some()) => Err(
                CoreError::Invalid(format!("{} belongs to another company", r.full_name())),
            ),
            (None, Some(_)) => Err(CoreError::Invalid(format!(
                "choose which company works on {} first",
                r.full_name()
            ))),
            _ => Ok(r),
        }
    }

    /// The other automation or employee must be of the same company.
    async fn github_action_allowed(&self, spec: &GitHubWatchSpec) -> CoreResult<()> {
        let same = match &spec.action {
            GitHubAction::StartAutomation { workflow_id } => {
                self.automation.get(*workflow_id).await?.spec.company == spec.company
            }
            GitHubAction::CreateTask {
                assignee_id: Some(e),
                ..
            } => Some(self.org.get_employee(*e).await?.company_id) == spec.company,
            _ => true,
        };
        if same {
            Ok(())
        } else {
            Err(CoreError::Invalid(
                "an automation may only use employees and automations of its own company".into(),
            ))
        }
    }

    /// Create an automation that GitHub starts. Owner only, audited; it
    /// starts switched off, and its list on GitHub is first read after it is
    /// switched on.
    pub async fn github_watch_create(
        &self,
        actor: &Actor,
        spec: &GitHubWatchSpec,
    ) -> CoreResult<Workflow> {
        self.require_repo_owner(actor).await?;
        let workflow = spec.to_workflow().map_err(CoreError::Invalid)?;
        let logins = spec.logins().map_err(CoreError::Invalid)?;
        let label = spec.clean_label().map_err(CoreError::Invalid)?;
        if let Some(c) = spec.company {
            self.org.get_company(c).await?;
        }
        let repo = self
            .github_repo_for(spec.repository_id, spec.company)
            .await?;
        self.github_action_allowed(spec).await?;
        if self.repos.github.store.all().await?.len() >= MAX_WATCHES {
            return Err(CoreError::Conflict(format!(
                "there are already {MAX_WATCHES} automations started by GitHub"
            )));
        }
        self.security
            .require_and_record(
                actor,
                automation_action(spec.company),
                &automation_resource(spec.company),
                json!({
                    "automation": "create_github",
                    "repository": repo.full_name(),
                    "event": spec.event,
                    "label": label,
                    "people": logins,
                    "action": spec.action,
                }),
            )
            .await?;
        let outcome = self.github_watch_save(spec, workflow, label, &logins).await;
        self.audit_automation_failure(actor, spec.company, "create_github", &outcome)
            .await;
        outcome
    }

    async fn github_watch_save(
        &self,
        spec: &GitHubWatchSpec,
        workflow: WorkflowSpec,
        label: Option<String>,
        logins: &[String],
    ) -> CoreResult<Workflow> {
        let gh = &self.repos.github;
        let (_, api) = gh
            .clients
            .client_for(spec.repository_id)
            .await
            .map_err(ci_err)?;
        let mut people = Vec::with_capacity(logins.len());
        for login in logins {
            people.push(resolve_person(api.as_ref(), login).await?);
        }
        let wf = self.automation.create(workflow).await?;
        let watch = Watch::new(wf.id, spec.repository_id, spec.event, label, people);
        if let Err(e) = gh.store.insert(&watch, aai_core::now()).await {
            // Without its watch the automation could never start: take it back.
            if let Err(undo) = self.automation.delete(wf.id).await {
                tracing::error!(workflow = %wf.id, error = %undo, "could not remove a half-created GitHub automation");
            }
            return Err(e);
        }
        Ok(wf)
    }

    /// Every GitHub automation with its last check and newest events.
    pub async fn github_watches(&self) -> CoreResult<Vec<GitHubWatchView>> {
        let gh = &self.repos.github;
        let mut out = Vec::new();
        for w in gh.store.all().await? {
            let repository = gh
                .repos
                .get(w.repository_id)
                .await?
                .map(|r| r.full_name())
                .unwrap_or_default();
            out.push(GitHubWatchView {
                recent: gh.store.recent(w.workflow_id, 10).await?,
                workflow_id: w.workflow_id,
                repository_id: w.repository_id,
                repository,
                event: w.event,
                label: w.label,
                people: w.people.into_iter().map(|p| p.login).collect(),
                watching: w.baseline_at.is_some(),
                last_checked_at: w.last_checked_at,
                next_check_at: w.next_check_at,
                rate_limited_until: w.rate_limited_until,
                last_error: w.last_error,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> GitHubWatchSpec {
        GitHubWatchSpec {
            name: "Triage".into(),
            company: Some(CompanyId::new()),
            repository_id: RepositoryId::new(),
            event: GitHubEvent::IssueOpened,
            label: None,
            people: vec!["@alice".into(), "Alice".into(), " ".into()],
            action: GitHubAction::Notify,
            max_runs_per_hour: None,
        }
    }

    #[test]
    fn logins_are_cleaned_and_required() {
        assert_eq!(spec().logins().unwrap(), vec!["alice"]);
        let with = |p: &[&str]| {
            GitHubWatchSpec {
                people: p.iter().map(|s| s.to_string()).collect(),
                ..spec()
            }
            .logins()
        };
        assert!(with(&[]).is_err());
        assert!(with(&["a/../b"]).is_err());
        assert!(with(&["two words"]).is_err());
        assert_eq!(with(&["dependabot[bot]"]).unwrap(), vec!["dependabot[bot]"]);
        let many: Vec<String> = (0..=MAX_PEOPLE).map(|i| format!("u{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(with(&many).is_err());
    }

    #[test]
    fn the_workflow_is_off_capped_and_recognised() {
        for event in GitHubEvent::ALL {
            let wf = GitHubWatchSpec { event, ..spec() }.to_workflow().unwrap();
            assert!(!wf.enabled);
            assert_eq!(wf.max_runs_per_hour, Some(DEFAULT_HOOK_RUNS_PER_HOUR));
            assert_eq!(GitHubEvent::of(&wf.trigger), Some(event));
        }
        let no_label = GitHubWatchSpec {
            event: GitHubEvent::LabelAdded,
            ..spec()
        };
        assert!(no_label.clean_label().is_err());
        let homeless = GitHubWatchSpec {
            company: None,
            action: GitHubAction::CreateTask {
                instructions: "Look at it".into(),
                assignee_id: None,
            },
            ..spec()
        };
        assert!(homeless.to_workflow().is_err());
    }
}
