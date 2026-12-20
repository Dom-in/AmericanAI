//! Click-through targets and what the owner is currently looking at.

use crate::kind::NotifyKind;
use serde::{Deserialize, Serialize};

/// Longest id carried in a deep link.
pub const MAX_LINK_ID: usize = 128;

/// A desktop screen a toast can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    /// Home, which shows the "needs attention" list.
    Home,
    /// The review queue (finished work and held tool calls).
    Reviews,
    /// Employees' questions to the owner.
    Questions,
    Task,
    Run,
    Planning,
    Project,
    Assistant,
    /// The automations screen, which lists held runs at the top.
    Automations,
    /// The notification centre (title-bar bell). No route of its own.
    Notifications,
    Accounts,
    /// Spend and budgets (`/budgets`).
    Budget,
    /// Settings, where the missing-tool checks live.
    Settings,
}

impl Screen {
    /// List screens show every item of their kind, so having one open
    /// suppresses toasts for any item on it, not only one id.
    pub fn is_list(self) -> bool {
        !matches!(
            self,
            Screen::Task | Screen::Run | Screen::Planning | Screen::Project
        )
    }
}

/// Where clicking a toast goes: a screen and, for detail screens, an id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeepLink {
    pub screen: Screen,
    pub id: Option<String>,
}

impl DeepLink {
    /// A link to `screen`, keeping `id` only if it is a plain identifier
    /// (ASCII letters, digits, `-`, `_`, `.`, `:`; at most [`MAX_LINK_ID`]).
    /// Anything else is dropped so a route can never be built from
    /// untrusted text.
    pub fn new(screen: Screen, id: Option<&str>) -> Self {
        Self {
            screen,
            id: id.and_then(clean_id),
        }
    }

    pub fn screen(screen: Screen) -> Self {
        Self { screen, id: None }
    }

    /// The link for one item of `kind` with subject `id`.
    pub fn for_item(kind: NotifyKind, id: &str) -> Self {
        let screen = screen_for(kind);
        if screen.is_list() && !matches!(screen, Screen::Reviews | Screen::Settings) {
            return Self::screen(screen);
        }
        Self::new(screen, Some(id))
    }

    /// The link for several items of `kind`: the list they appear on.
    pub fn for_many(kind: NotifyKind) -> Self {
        match screen_for(kind) {
            Screen::Task | Screen::Run | Screen::Planning | Screen::Project => {
                Self::screen(Screen::Home)
            }
            other => Self::screen(other),
        }
    }

    /// The desktop route (see `apps/desktop/src/app/routes.tsx`), when one exists.
    pub fn route(&self) -> Option<String> {
        let with_id = |base: &str| match &self.id {
            Some(id) => format!("{base}/{id}"),
            None => base.to_string(),
        };
        match self.screen {
            Screen::Home => Some("/".into()),
            Screen::Reviews => Some("/reviews".into()),
            Screen::Questions => Some("/questions".into()),
            Screen::Task => Some(with_id("/tasks")),
            Screen::Run => Some(with_id("/agents")),
            Screen::Planning => Some(with_id("/planning")),
            Screen::Project => Some(with_id("/projects")),
            Screen::Assistant => Some("/assistant".into()),
            Screen::Automations => Some("/automations".into()),
            Screen::Accounts => Some("/connections".into()),
            Screen::Settings => Some("/settings".into()),
            Screen::Budget => Some("/budgets".into()),
            Screen::Notifications => None,
        }
    }
}

fn screen_for(kind: NotifyKind) -> Screen {
    use NotifyKind::*;
    match kind {
        ToolApproval | Review => Screen::Reviews,
        AutomationApproval => Screen::Automations,
        Question => Screen::Questions,
        PlanDecision => Screen::Planning,
        AssistantProposal => Screen::Assistant,
        InboxMessage | SystemNotice | Progress => Screen::Notifications,
        RunFailed | RunBlocked | RunStalled | AgentResumed | ProviderSwitched => Screen::Run,
        TaskFailed | TaskBlocked | TaskCompleted => Screen::Task,
        MilestoneReached => Screen::Project,
        BudgetIncident => Screen::Budget,
        MissingTool => Screen::Settings,
        UsageLimit | AccountProblem | AllAccountsAuthFailed => Screen::Accounts,
        EmergencyStop => Screen::Home,
    }
}

fn clean_id(id: &str) -> Option<String> {
    let id = id.trim();
    let ok = !id.is_empty()
        && id.len() <= MAX_LINK_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
        && !id.contains("..");
    ok.then(|| id.to_string())
}

/// What the owner is looking at, reported by the app on focus and route
/// changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusState {
    /// The main window is the foreground window.
    pub window_focused: bool,
    /// The screen open in the window, if known.
    pub open: Option<DeepLink>,
}

impl FocusState {
    pub fn background() -> Self {
        Self::default()
    }

    pub fn focused_on(link: DeepLink) -> Self {
        Self {
            window_focused: true,
            open: Some(link),
        }
    }

    /// Whether the owner can already see `link`: the window is focused and
    /// the same screen is open (the same id too, for detail screens).
    pub fn is_showing(&self, link: &DeepLink) -> bool {
        let Some(open) = self.open.as_ref().filter(|_| self.window_focused) else {
            return false;
        };
        open.screen == link.screen && (link.screen.is_list() || open.id == link.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrusted_ids_never_reach_a_route() {
        assert_eq!(DeepLink::new(Screen::Task, Some("../../etc")).id, None);
        assert_eq!(DeepLink::new(Screen::Task, Some("a/b")).id, None);
        assert_eq!(DeepLink::new(Screen::Task, Some("a b")).id, None);
        assert_eq!(DeepLink::new(Screen::Task, Some(&"x".repeat(129))).id, None);
        let ok = DeepLink::new(Screen::Task, Some("0190a-b_c.d:1"));
        assert_eq!(ok.route().as_deref(), Some("/tasks/0190a-b_c.d:1"));
    }

    #[test]
    fn many_items_link_to_a_list() {
        assert_eq!(
            DeepLink::for_many(NotifyKind::RunFailed).screen,
            Screen::Home
        );
        assert_eq!(
            DeepLink::for_many(NotifyKind::ToolApproval).screen,
            Screen::Reviews
        );
        assert_eq!(
            DeepLink::for_item(NotifyKind::Question, "q1")
                .route()
                .as_deref(),
            Some("/questions")
        );
        assert_eq!(DeepLink::for_item(NotifyKind::UsageLimit, "acc1").id, None);
        assert_eq!(
            DeepLink::for_item(NotifyKind::AutomationApproval, "g1")
                .route()
                .as_deref(),
            Some("/automations")
        );
        assert_eq!(
            DeepLink::for_item(NotifyKind::RunFailed, "r1")
                .route()
                .as_deref(),
            Some("/agents/r1")
        );
    }
}
