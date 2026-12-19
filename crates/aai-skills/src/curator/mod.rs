//! The curator: keeps the set of installed skills small and relevant.
//!
//! Every installed skill has a lifecycle state:
//!
//! ```text
//! active --(unused stale_after_days)--> stale --(unused archive_after_days)--> archived
//!   ^                                     |                                       |
//!   +----------(used again)---------------+               restore (owner) --------+
//! ```
//!
//! *Stale* skills are still served; the state is a warning on the Skills
//! screen. *Archived* skills are hidden from every agent (catalogue, load,
//! files) but nothing is deleted: restoring one makes it active again.
//! *Pinned* skills are never changed by the curator. *Locked* skills are not
//! changed by anyone (curator, archive, restore, an approved proposal that
//! would replace it) until unlocked.
//!
//! Idle time is measured from the latest of: the last load recorded in the
//! usage counters, the approval of the installed version, and the last
//! manual restore. Planning is pure ([`plan`]); applying a plan
//! re-checks every change against the current state and usage inside one
//! write transaction, so what the owner saw in the dry run is the most that
//! can happen.

pub(crate) mod store;

use crate::model::SkillRef;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Lifecycle state of an installed skill.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LifecycleState {
    #[default]
    Active,
    Stale,
    Archived,
}

impl LifecycleState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Stale => "stale",
            Self::Archived => "archived",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "active" => Self::Active,
            "stale" => Self::Stale,
            "archived" => Self::Archived,
            _ => return None,
        })
    }
}

/// Stored lifecycle of one skill. A skill without a stored row is active,
/// unpinned and unlocked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillLifecycle {
    pub state: LifecycleState,
    pub pinned: bool,
    pub locked: bool,
    pub state_changed_at: Option<DateTime<Utc>>,
    pub revived_at: Option<DateTime<Utc>>,
    pub reason: Option<String>,
    pub updated_by: Option<String>,
}

impl Default for SkillLifecycle {
    fn default() -> Self {
        Self {
            state: LifecycleState::Active,
            pinned: false,
            locked: false,
            state_changed_at: None,
            revived_at: None,
            reason: None,
            updated_by: None,
        }
    }
}

/// An installed skill with its lifecycle and usage: one row of the upkeep view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillUpkeep {
    pub skill: SkillRef,
    pub lifecycle: SkillLifecycle,
    /// From the usage counters `load` maintains.
    pub times_loaded: u64,
    pub last_used_at: Option<DateTime<Utc>>,
    /// When the installed version was approved.
    pub approved_at: Option<DateTime<Utc>>,
}

impl SkillUpkeep {
    /// The moment idle time is counted from.
    pub fn idle_since(&self) -> Option<DateTime<Utc>> {
        [
            self.last_used_at,
            self.approved_at,
            self.lifecycle.revived_at,
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

/// Thresholds of the curator, in whole days without use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuratorConfig {
    pub stale_after_days: u32,
    pub archive_after_days: u32,
}

impl Default for CuratorConfig {
    fn default() -> Self {
        Self {
            stale_after_days: 30,
            archive_after_days: 90,
        }
    }
}

impl CuratorConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.stale_after_days == 0 {
            return Err("stale_after_days must be at least 1".into());
        }
        if self.archive_after_days <= self.stale_after_days {
            return Err("archive_after_days must be greater than stale_after_days".into());
        }
        Ok(())
    }
}

/// One state change the curator would make.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuratorChange {
    pub skill: SkillRef,
    pub from: LifecycleState,
    pub to: LifecycleState,
    /// Whole days since [`SkillUpkeep::idle_since`]; `None` if the skill has no reference time at all.
    pub idle_days: Option<i64>,
    /// Last use the plan was based on. Applying skips the change if the skill was used after this.
    pub last_used_at: Option<DateTime<Utc>>,
    pub times_loaded: u64,
    pub reason: String,
}

impl CuratorChange {
    /// The only transitions the curator makes on its own.
    pub fn is_curator_transition(&self) -> bool {
        matches!(
            (self.from, self.to),
            (LifecycleState::Active, LifecycleState::Stale)
                | (LifecycleState::Stale, LifecycleState::Archived)
                | (LifecycleState::Stale, LifecycleState::Active)
        )
    }
}

/// A change the curator would make but may not, because the skill is pinned or locked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldChange {
    pub change: CuratorChange,
    pub held_because: String,
}

/// The dry-run report: what applying would change, and what it leaves alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuratorPlan {
    pub generated_at: DateTime<Utc>,
    pub config: CuratorConfig,
    pub changes: Vec<CuratorChange>,
    pub held: Vec<HeldChange>,
    /// Skills looked at that need no change.
    pub unchanged: usize,
}

/// What applying a plan did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CuratorOutcome {
    pub applied: Vec<CuratorChange>,
    /// Changes not made, with the reason (state changed, used since the plan, pinned or locked since).
    pub skipped: Vec<HeldChange>,
}

fn idle_days(upkeep: &SkillUpkeep, now: DateTime<Utc>) -> Option<i64> {
    upkeep
        .idle_since()
        .map(|since| (now - since).num_days().max(0))
}

/// Decide what the curator would change. Pure: reads nothing, writes nothing.
pub fn plan(skills: &[SkillUpkeep], config: CuratorConfig, now: DateTime<Utc>) -> CuratorPlan {
    let mut out = CuratorPlan {
        generated_at: now,
        config,
        changes: Vec::new(),
        held: Vec::new(),
        unchanged: 0,
    };
    for s in skills {
        let idle = idle_days(s, now);
        let days = idle.unwrap_or(i64::MAX);
        let (to, reason) = match s.lifecycle.state {
            LifecycleState::Active if days >= i64::from(config.stale_after_days) => (
                LifecycleState::Stale,
                format!(
                    "not used for {} day(s) (stale after {})",
                    idle.map_or("an unknown number of".into(), |d| d.to_string()),
                    config.stale_after_days
                ),
            ),
            LifecycleState::Stale if days >= i64::from(config.archive_after_days) => (
                LifecycleState::Archived,
                format!(
                    "not used for {} day(s) (archived after {}); restorable",
                    idle.map_or("an unknown number of".into(), |d| d.to_string()),
                    config.archive_after_days
                ),
            ),
            LifecycleState::Stale if days < i64::from(config.stale_after_days) => (
                LifecycleState::Active,
                format!(
                    "used again {} day(s) ago",
                    idle.map_or("?".into(), |d| d.to_string())
                ),
            ),
            _ => {
                out.unchanged += 1;
                continue;
            }
        };
        let change = CuratorChange {
            skill: s.skill.clone(),
            from: s.lifecycle.state,
            to,
            idle_days: idle,
            last_used_at: s.last_used_at,
            times_loaded: s.times_loaded,
            reason,
        };
        let held = if s.lifecycle.locked {
            Some("locked")
        } else if s.lifecycle.pinned {
            Some("pinned")
        } else {
            None
        };
        match held {
            Some(why) => out.held.push(HeldChange {
                change,
                held_because: why.into(),
            }),
            None => out.changes.push(change),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn upkeep(name: &str, state: LifecycleState, used_days_ago: Option<i64>) -> SkillUpkeep {
        let now = t0();
        SkillUpkeep {
            skill: SkillRef::new("p", name),
            lifecycle: SkillLifecycle {
                state,
                ..SkillLifecycle::default()
            },
            times_loaded: used_days_ago.map_or(0, |_| 3),
            last_used_at: used_days_ago.map(|d| now - Duration::days(d)),
            approved_at: Some(now - Duration::days(400)),
        }
    }

    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-06-01T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn transitions_follow_the_thresholds() {
        use LifecycleState::*;
        let skills = vec![
            upkeep("fresh", Active, Some(3)),
            upkeep("idle", Active, Some(31)),
            upkeep("very-idle", Active, Some(500)),
            upkeep("stale-young", Stale, Some(45)),
            upkeep("stale-old", Stale, Some(91)),
            upkeep("revived", Stale, Some(1)),
            upkeep("archived", Archived, Some(900)),
            upkeep("never-used", Active, None),
        ];
        let p = plan(&skills, CuratorConfig::default(), t0());
        let got: Vec<_> = p
            .changes
            .iter()
            .map(|c| (c.skill.name.as_str(), c.from, c.to))
            .collect();
        assert_eq!(
            got,
            [
                ("idle", Active, Stale),
                ("very-idle", Active, Stale),
                ("stale-old", Stale, Archived),
                ("revived", Stale, Active),
                ("never-used", Active, Stale),
            ]
        );
        assert_eq!(p.unchanged, 3);
        assert!(p.changes.iter().all(CuratorChange::is_curator_transition));
        assert_eq!(
            p.changes[4].idle_days,
            Some(400),
            "approval time counts when never used"
        );
    }

    #[test]
    fn a_restore_restarts_the_idle_clock() {
        let mut s = upkeep("x", LifecycleState::Active, Some(200));
        s.lifecycle.revived_at = Some(t0() - Duration::days(2));
        let p = plan(&[s], CuratorConfig::default(), t0());
        assert!(p.changes.is_empty());
        assert_eq!(p.unchanged, 1);
    }

    #[test]
    fn pinned_and_locked_skills_are_held_with_the_reason() {
        let mut pinned = upkeep("pinned", LifecycleState::Active, Some(100));
        pinned.lifecycle.pinned = true;
        let mut locked = upkeep("locked", LifecycleState::Stale, Some(100));
        locked.lifecycle.locked = true;
        locked.lifecycle.pinned = true;
        let p = plan(&[pinned, locked], CuratorConfig::default(), t0());
        assert!(p.changes.is_empty());
        let held: Vec<_> = p
            .held
            .iter()
            .map(|h| (h.change.skill.name.as_str(), h.held_because.as_str()))
            .collect();
        assert_eq!(held, [("pinned", "pinned"), ("locked", "locked")]);
    }

    #[test]
    fn config_is_validated() {
        assert!(CuratorConfig::default().validate().is_ok());
        let bad = CuratorConfig {
            stale_after_days: 10,
            archive_after_days: 10,
        };
        assert!(bad.validate().is_err());
        let zero = CuratorConfig {
            stale_after_days: 0,
            archive_after_days: 10,
        };
        assert!(zero.validate().is_err());
    }
}
