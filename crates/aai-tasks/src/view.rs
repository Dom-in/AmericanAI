//! Sorting and saved views for task lists.

use crate::ids::SavedViewId;
use crate::model::Task;
use crate::repo::TaskFilter;
use aai_core::id::CompanyId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::str::FromStr;

/// What to order a task list by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortKey {
    /// Creation time (oldest first when ascending). The default.
    #[default]
    Created,
    Updated,
    /// Low to Critical when ascending.
    Priority,
    /// Earliest deadline first when ascending; tasks without one always come last.
    Deadline,
    /// The manual order set by `reorder`.
    Rank,
    /// Case-insensitive title.
    Title,
    /// Lifecycle order of the core statuses.
    Status,
    /// Search relevance: keeps the order the search produced. In a plain
    /// listing this is the same as `Created`.
    Relevance,
}

/// A sort order: a key and a direction. Ties fall back to age then id, so
/// the result is always deterministic.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskSort {
    pub by: SortKey,
    pub descending: bool,
}

impl TaskSort {
    pub fn by(by: SortKey) -> Self {
        Self {
            by,
            descending: false,
        }
    }

    pub fn descending(mut self) -> Self {
        self.descending = true;
        self
    }
}

/// Sort tasks in place. `Relevance` leaves the given order untouched.
pub fn sort_tasks(tasks: &mut [Task], sort: TaskSort) {
    if sort.by == SortKey::Relevance {
        return;
    }
    let directed = |o: Ordering| if sort.descending { o.reverse() } else { o };
    tasks.sort_by(|a, b| {
        let primary = match sort.by {
            SortKey::Created | SortKey::Relevance => Ordering::Equal,
            SortKey::Updated => directed(a.updated_at.cmp(&b.updated_at)),
            SortKey::Priority => directed(a.priority.cmp(&b.priority)),
            SortKey::Deadline => match (a.deadline, b.deadline) {
                (Some(x), Some(y)) => directed(x.cmp(&y)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            },
            SortKey::Rank => directed(a.rank.cmp(&b.rank)),
            SortKey::Title => directed(a.title.to_lowercase().cmp(&b.title.to_lowercase())),
            SortKey::Status => directed(a.status.cmp(&b.status)),
        };
        let age = a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id));
        primary.then(if sort.by == SortKey::Created {
            directed(age)
        } else {
            age
        })
    });
}

/// How a saved view is displayed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewLayout {
    Board,
    #[default]
    List,
    Timeline,
    Calendar,
}

impl ViewLayout {
    pub const ALL: [ViewLayout; 4] = [
        ViewLayout::Board,
        ViewLayout::List,
        ViewLayout::Timeline,
        ViewLayout::Calendar,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            ViewLayout::Board => "board",
            ViewLayout::List => "list",
            ViewLayout::Timeline => "timeline",
            ViewLayout::Calendar => "calendar",
        }
    }
}

impl FromStr for ViewLayout {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ViewLayout::ALL
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| format!("unknown view layout {s:?}"))
    }
}

/// A named, persisted combination of filter, sort and layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedView {
    pub id: SavedViewId,
    pub company: CompanyId,
    pub name: String,
    /// Always scoped to `company` when the view is run, whatever it says.
    pub filter: TaskFilter,
    pub sort: TaskSort,
    pub layout: ViewLayout,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
