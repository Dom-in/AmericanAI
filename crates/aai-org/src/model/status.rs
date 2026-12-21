//! Employment status and its transition table.

use serde::{Deserialize, Serialize};
use std::fmt;

/// What an employee is doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmploymentStatus {
    /// Idle and able to take work.
    Available,
    /// Executing a task.
    Working,
    /// Breaking work down before executing.
    Planning,
    /// Paused on something external (a reply, an approval, a dependency).
    Waiting,
    /// Cannot proceed without intervention.
    Blocked,
    /// Reviewing someone else's work.
    Reviewing,
    /// Temporarily resting (e.g. rate-limit or budget cool-down).
    OnBreak,
    /// Barred from all activity until explicitly reinstated.
    Suspended,
    /// Not running (app closed, or switched off by the owner).
    Offline,
    /// No longer employed. The record is kept for history; the only way back is
    /// `OrgService::bring_back_employee`.
    Retired,
}

/// Why a status transition is not allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitionDenied {
    /// Source and target are the same status.
    NoChange,
    /// A retired employee has no ordinary status change left.
    Terminal,
    /// A suspended employee only returns through an explicit reinstatement.
    RequiresReinstate,
    /// An employee on break or offline must become available before starting work.
    MustBeAvailableFirst,
}

impl TransitionDenied {
    pub fn reason(self) -> &'static str {
        match self {
            Self::NoChange => "the employee already has this status",
            Self::Terminal => "a retired employee cannot change status",
            Self::RequiresReinstate => "a suspended employee must be explicitly reinstated first",
            Self::MustBeAvailableFirst => "the employee must become available before starting work",
        }
    }
}

impl EmploymentStatus {
    pub const ALL: [Self; 10] = [
        Self::Available,
        Self::Working,
        Self::Planning,
        Self::Waiting,
        Self::Blocked,
        Self::Reviewing,
        Self::OnBreak,
        Self::Suspended,
        Self::Offline,
        Self::Retired,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Working => "working",
            Self::Planning => "planning",
            Self::Waiting => "waiting",
            Self::Blocked => "blocked",
            Self::Reviewing => "reviewing",
            Self::OnBreak => "on_break",
            Self::Suspended => "suspended",
            Self::Offline => "offline",
            Self::Retired => "retired",
        }
    }

    /// Engaged in a piece of work (in any phase of it).
    pub fn is_engaged(self) -> bool {
        matches!(
            self,
            Self::Working | Self::Planning | Self::Waiting | Self::Blocked | Self::Reviewing
        )
    }

    /// Still part of the company (counts towards headcount).
    pub fn is_employed(self) -> bool {
        self != Self::Retired
    }

    /// Idle and able to pick up new work immediately.
    pub fn has_capacity(self) -> bool {
        self == Self::Available
    }

    /// The transition table.
    ///
    /// * `Retired` is terminal here; the owner can bring someone back, which is
    ///   its own operation with its own checks.
    /// * `Suspended` can only go to `Retired`; returning to work happens through
    ///   the dedicated reinstate operation, never through an ordinary status change.
    /// * `OnBreak` and `Offline` must pass through `Available` before any engaged status.
    /// * `Available` and the engaged statuses may move to any other status.
    pub fn check_transition(self, to: Self) -> Result<(), TransitionDenied> {
        if self == to {
            return Err(TransitionDenied::NoChange);
        }
        match self {
            Self::Retired => Err(TransitionDenied::Terminal),
            Self::Suspended => match to {
                Self::Retired => Ok(()),
                _ => Err(TransitionDenied::RequiresReinstate),
            },
            Self::OnBreak | Self::Offline => {
                if to.is_engaged() {
                    Err(TransitionDenied::MustBeAvailableFirst)
                } else {
                    Ok(())
                }
            }
            Self::Available
            | Self::Working
            | Self::Planning
            | Self::Waiting
            | Self::Blocked
            | Self::Reviewing => Ok(()),
        }
    }

    pub fn can_transition_to(self, to: Self) -> bool {
        self.check_transition(to).is_ok()
    }
}

impl fmt::Display for EmploymentStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::EmploymentStatus::*;
    use super::*;

    #[test]
    fn as_str_matches_serde_representation() {
        for s in EmploymentStatus::ALL {
            assert_eq!(
                serde_json::to_value(s).unwrap(),
                serde_json::Value::String(s.as_str().into())
            );
        }
    }

    #[test]
    fn retired_is_terminal() {
        for to in EmploymentStatus::ALL {
            assert!(
                !Retired.can_transition_to(to),
                "retired -> {to} must be rejected"
            );
        }
        assert_eq!(
            Retired.check_transition(Available),
            Err(TransitionDenied::Terminal)
        );
    }

    #[test]
    fn suspended_only_leaves_by_reinstatement_or_retirement() {
        for to in EmploymentStatus::ALL {
            let expected = to == Retired;
            assert_eq!(
                Suspended.can_transition_to(to),
                expected,
                "suspended -> {to}"
            );
        }
        assert_eq!(
            Suspended.check_transition(Available),
            Err(TransitionDenied::RequiresReinstate)
        );
        assert_eq!(
            Suspended.check_transition(Working),
            Err(TransitionDenied::RequiresReinstate)
        );
    }

    #[test]
    fn break_and_offline_must_return_to_available_before_work() {
        for from in [OnBreak, Offline] {
            for to in [Working, Planning, Waiting, Blocked, Reviewing] {
                assert_eq!(
                    from.check_transition(to),
                    Err(TransitionDenied::MustBeAvailableFirst),
                    "{from} -> {to}"
                );
            }
            for to in [Available, Suspended, Retired] {
                assert!(from.can_transition_to(to), "{from} -> {to}");
            }
        }
        assert!(OnBreak.can_transition_to(Offline));
        assert!(Offline.can_transition_to(OnBreak));
    }

    #[test]
    fn available_and_engaged_states_move_freely() {
        for from in [Available, Working, Planning, Waiting, Blocked, Reviewing] {
            for to in EmploymentStatus::ALL {
                assert_eq!(from.can_transition_to(to), from != to, "{from} -> {to}");
            }
        }
    }

    #[test]
    fn same_status_is_reported_as_no_change() {
        for s in EmploymentStatus::ALL {
            assert_eq!(s.check_transition(s), Err(TransitionDenied::NoChange));
        }
    }

    #[test]
    fn classification_helpers() {
        assert!(Working.is_engaged() && Reviewing.is_engaged());
        assert!(!Available.is_engaged() && !OnBreak.is_engaged() && !Suspended.is_engaged());
        assert!(Suspended.is_employed() && !Retired.is_employed());
        assert!(Available.has_capacity());
        assert_eq!(
            EmploymentStatus::ALL
                .iter()
                .filter(|s| s.has_capacity())
                .count(),
            1
        );
    }
}
