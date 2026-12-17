//! Search, sorted listings and saved views.

use super::{TaskService, required_text};
use crate::error::TaskError;
use crate::ids::SavedViewId;
use crate::model::Task;
use crate::repo::TaskFilter;
use crate::view::{SavedView, SortKey, TaskSort, ViewLayout, sort_tasks};
use aai_core::EventKind;
use aai_core::id::{CompanyId, TaskId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

/// How text search is carried out on this database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchBackend {
    /// SQLite FTS5: every word must match the start of a word in the title
    /// or description; results are ranked (title matches weigh more).
    Fts5,
    /// Fallback when FTS5 is unavailable: every word must occur somewhere in
    /// the title or description (case-insensitive substring).
    Substring,
}

/// Input for [`TaskService::create_saved_view`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewSavedView {
    pub company: CompanyId,
    pub name: String,
    #[serde(default)]
    pub filter: TaskFilter,
    #[serde(default)]
    pub sort: TaskSort,
    #[serde(default)]
    pub layout: ViewLayout,
}

/// Fields to change on a saved view; `None` leaves a field untouched.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedViewPatch {
    pub name: Option<String>,
    pub filter: Option<TaskFilter>,
    pub sort: Option<TaskSort>,
    pub layout: Option<ViewLayout>,
}

const MAX_QUERY_WORDS: usize = 16;
const MAX_WORD_CHARS: usize = 64;

/// The words of a search query: whitespace-separated, control characters
/// removed, bounded in number and length.
fn query_words(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| !c.is_control())
                .take(MAX_WORD_CHARS)
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .take(MAX_QUERY_WORDS)
        .collect()
}

/// Turn free text into a well-formed FTS5 expression, or `None` when the
/// text contains nothing FTS5 could match.
///
/// Each word becomes a quoted string (so no character of it is ever read as
/// FTS5 syntax) with a prefix star; words are implicitly ANDed. Words without
/// a letter or digit are dropped, since the tokenizer would discard them.
pub(crate) fn fts_expression(query: &str) -> Option<String> {
    let parts: Vec<String> = query_words(query)
        .into_iter()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"")))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

impl TaskService {
    /// Which search backend this database supports. Decided once, on first
    /// use: the FTS5 index is created (and filled from existing tasks) if the
    /// SQLite build has FTS5; otherwise search uses substring matching.
    pub async fn search_backend(&self) -> Result<SearchBackend, TaskError> {
        let available = self
            .fts_cell()
            .get_or_try_init(|| async { self.search_repo().ensure_index().await })
            .await?;
        Ok(if *available {
            SearchBackend::Fts5
        } else {
            SearchBackend::Substring
        })
    }

    /// Search a company's tasks by title and description, narrowed by `filter`.
    ///
    /// Any query text is safe: it is never interpreted as query syntax and
    /// can not produce an error. A blank query returns everything the filter
    /// matches. With [`SortKey::Relevance`] results come best match first
    /// (FTS5 rank; with the substring fallback, title matches first, then
    /// age); any other sort key orders the matches by that key.
    pub async fn search_tasks(
        &self,
        company: CompanyId,
        query: &str,
        filter: &TaskFilter,
        sort: TaskSort,
    ) -> Result<Vec<Task>, TaskError> {
        self.require_company(company).await?;
        let mut filter = filter.clone();
        filter.company = Some(company);
        let mut tasks = self.tasks().list_at(&filter, self.now()).await?;
        let words = query_words(query);
        if words.is_empty() {
            sort_tasks(&mut tasks, sort);
            return Ok(tasks);
        }
        let ranked = match (self.search_backend().await?, fts_expression(query)) {
            (SearchBackend::Fts5, Some(expression)) => {
                match self.search_repo().matching(company, &expression).await {
                    Ok(ids) => Some(ids),
                    Err(e) => {
                        // The expression is built to be valid, so this should
                        // not happen; if it does, search must still answer.
                        tracing::warn!(error = %e, "FTS5 query failed; falling back to substring search");
                        None
                    }
                }
            }
            _ => None,
        };
        match ranked {
            Some(ids) => {
                let position: HashMap<TaskId, usize> =
                    ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
                tasks.retain(|t| position.contains_key(&t.id));
                tasks.sort_by_key(|t| position.get(&t.id).copied().unwrap_or(usize::MAX));
            }
            None => {
                let needles: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
                let hits = |text: &str| {
                    let text = text.to_lowercase();
                    needles.iter().filter(|n| text.contains(n.as_str())).count()
                };
                tasks.retain(|t| {
                    let haystack = format!("{}\n{}", t.title, t.description).to_lowercase();
                    needles.iter().all(|n| haystack.contains(n.as_str()))
                });
                // Stable sort over the oldest-first listing: title matches first.
                tasks.sort_by_key(|t| std::cmp::Reverse(hits(&t.title)));
            }
        }
        sort_tasks(&mut tasks, sort);
        Ok(tasks)
    }

    /// Tasks matching the filter in the given order.
    pub async fn list_tasks_sorted(
        &self,
        filter: &TaskFilter,
        sort: TaskSort,
    ) -> Result<Vec<Task>, TaskError> {
        let mut tasks = self.tasks().list_at(filter, self.now()).await?;
        sort_tasks(&mut tasks, sort);
        Ok(tasks)
    }

    /// Save a named filter + sort + layout for a company.
    pub async fn create_saved_view(&self, new: NewSavedView) -> Result<SavedView, TaskError> {
        let _guard = self.lock().await;
        self.require_company(new.company).await?;
        let name = self.check_view_name(new.company, &new.name, None).await?;
        let at = self.now();
        let mut filter = new.filter;
        filter.company = Some(new.company);
        let view = SavedView {
            id: SavedViewId::new(),
            company: new.company,
            name,
            filter,
            sort: new.sort,
            layout: new.layout,
            created_at: at,
            updated_at: at,
        };
        self.board_repo().insert_view(&view).await?;
        self.publish(
            EventKind::SettingsChanged,
            format!("Saved task view \"{}\"", view.name),
            json!({"change": "saved_view_created", "company_id": view.company, "saved_view_id": view.id}),
        );
        Ok(view)
    }

    pub async fn update_saved_view(
        &self,
        id: SavedViewId,
        patch: SavedViewPatch,
    ) -> Result<SavedView, TaskError> {
        let _guard = self.lock().await;
        let mut view = self.get_saved_view(id).await?;
        if let Some(name) = patch.name {
            view.name = self.check_view_name(view.company, &name, Some(id)).await?;
        }
        if let Some(mut filter) = patch.filter {
            filter.company = Some(view.company);
            view.filter = filter;
        }
        if let Some(sort) = patch.sort {
            view.sort = sort;
        }
        if let Some(layout) = patch.layout {
            view.layout = layout;
        }
        view.updated_at = self.now();
        if !self.board_repo().update_view(&view).await? {
            return Err(TaskError::not_found("saved view", id));
        }
        self.publish(
            EventKind::SettingsChanged,
            format!("Updated task view \"{}\"", view.name),
            json!({"change": "saved_view_updated", "company_id": view.company, "saved_view_id": view.id}),
        );
        Ok(view)
    }

    pub async fn delete_saved_view(&self, id: SavedViewId) -> Result<(), TaskError> {
        let _guard = self.lock().await;
        let view = self.get_saved_view(id).await?;
        if !self.board_repo().delete_view(id).await? {
            return Err(TaskError::not_found("saved view", id));
        }
        self.publish(
            EventKind::SettingsChanged,
            format!("Deleted task view \"{}\"", view.name),
            json!({"change": "saved_view_deleted", "company_id": view.company, "saved_view_id": id}),
        );
        Ok(())
    }

    pub async fn get_saved_view(&self, id: SavedViewId) -> Result<SavedView, TaskError> {
        self.board_repo()
            .get_view(id)
            .await?
            .ok_or_else(|| TaskError::not_found("saved view", id))
    }

    /// A company's saved views, by name.
    pub async fn list_saved_views(&self, company: CompanyId) -> Result<Vec<SavedView>, TaskError> {
        Ok(self.board_repo().list_views(company).await?)
    }

    /// The tasks a saved view shows right now, in its order. The view's
    /// `text` filter, if any, goes through [`TaskService::search_tasks`].
    pub async fn run_saved_view(&self, id: SavedViewId) -> Result<Vec<Task>, TaskError> {
        let view = self.get_saved_view(id).await?;
        let mut filter = view.filter;
        match filter.text.take() {
            Some(text) => {
                // A plain listing has no relevance order; keep the search's.
                self.search_tasks(view.company, &text, &filter, view.sort)
                    .await
            }
            None => {
                let sort = if view.sort.by == SortKey::Relevance {
                    TaskSort::default()
                } else {
                    view.sort
                };
                filter.company = Some(view.company);
                self.list_tasks_sorted(&filter, sort).await
            }
        }
    }

    async fn check_view_name(
        &self,
        company: CompanyId,
        name: &str,
        except: Option<SavedViewId>,
    ) -> Result<String, TaskError> {
        let name = required_text("view name", name)?;
        if self
            .board_repo()
            .view_name_taken(company, &name, except)
            .await?
        {
            return Err(TaskError::Conflict(format!(
                "this company already has a view named \"{name}\""
            )));
        }
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_is_quoted_so_nothing_is_read_as_syntax() {
        assert_eq!(
            fts_expression("login bug").as_deref(),
            Some("\"login\"* \"bug\"*")
        );
        assert_eq!(
            fts_expression("a\"b OR NEAR(x)").as_deref(),
            Some("\"a\"\"b\"* \"OR\"* \"NEAR(x)\"*")
        );
        assert_eq!(fts_expression("  \t "), None);
        assert_eq!(fts_expression("*** -- ()"), None);
        assert_eq!(fts_expression("\u{0}\u{1}"), None);
    }

    #[test]
    fn queries_are_bounded() {
        let long = "word ".repeat(500);
        assert_eq!(query_words(&long).len(), MAX_QUERY_WORDS);
        let huge = "x".repeat(10_000);
        assert_eq!(query_words(&huge)[0].chars().count(), MAX_WORD_CHARS);
    }
}
