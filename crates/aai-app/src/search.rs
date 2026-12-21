//! Global search for the owner: companies, employees, tasks, projects,
//! AI Workspace conversations and messages, in one call.
//!
//! Messages are found by `aai-comms` search, read as the owner. With a
//! company scope, a message is kept only when its channel belongs to that
//! company, or, for a channel recorded without a company (direct messages),
//! when its author is an employee of that company. Tasks use the task
//! engine's own search (FTS5 where available). Names are matched by words:
//! every word of the query must occur in the name (case-insensitive).

use crate::AppCore;
use crate::company_scope::ShownCompanies;
use crate::conversations::ConversationId;
use aai_comms::{ChannelKind, Participant, SearchQuery};
use aai_core::id::{ChannelId, CompanyId, EmployeeId, ProjectId, TaskId};
use aai_core::{CoreError, CoreResult};
use aai_org::{Company, Employee};
use aai_tasks::{SortKey, TaskFilter, TaskSort};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Longest query accepted; the rest is ignored.
const MAX_QUERY_CHARS: usize = 200;
pub const DEFAULT_LIMIT_PER_KIND: usize = 8;
const MAX_LIMIT_PER_KIND: usize = 50;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GlobalSearchQuery {
    pub text: String,
    /// Only this company's records (and the owner's own conversations).
    pub company: Option<CompanyId>,
    /// Results per kind, 1 to 50. Defaults to 8.
    pub limit_per_kind: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    Company,
    Employee,
    Task,
    Project,
    Conversation,
    Message,
}

/// The screen a result opens.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "screen", rename_all = "snake_case")]
pub enum SearchTarget {
    Company {
        id: CompanyId,
    },
    Employee {
        id: EmployeeId,
    },
    Task {
        id: TaskId,
    },
    Project {
        id: ProjectId,
    },
    Conversation {
        id: ConversationId,
    },
    /// The departments of a company (a department channel's message).
    Departments {
        company_id: CompanyId,
    },
    /// A team channel or the announcements, on the Communication page.
    Channel {
        id: ChannelId,
    },
    /// No screen shows this record.
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchHit {
    pub kind: SearchKind,
    pub title: String,
    /// One line of context: a role, a status, an author and channel.
    pub detail: Option<String>,
    pub company_id: Option<CompanyId>,
    pub company_name: Option<String>,
    /// When the record last changed (messages: when posted).
    pub at: Option<DateTime<Utc>>,
    pub target: SearchTarget,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GlobalSearchResults {
    pub text: String,
    /// Grouped by kind in a fixed order: companies, employees, tasks,
    /// projects, conversations, messages.
    pub hits: Vec<SearchHit>,
    /// Kinds that had more matches than the limit.
    pub truncated: Vec<SearchKind>,
}

/// Lower-cased query words, at most 16.
fn words(text: &str) -> Vec<String> {
    text.chars()
        .take(MAX_QUERY_CHARS)
        .collect::<String>()
        .split_whitespace()
        .map(str::to_lowercase)
        .take(16)
        .collect()
}

/// `None` when not every word occurs in `haystack`; otherwise a rank (lower is better).
fn name_rank(words: &[String], haystack: &str) -> Option<u8> {
    let h = haystack.to_lowercase();
    if !words.iter().all(|w| h.contains(w.as_str())) {
        return None;
    }
    let first = words.first().map(String::as_str).unwrap_or_default();
    Some(if h.starts_with(first) {
        0
    } else if h.split_whitespace().any(|t| t.starts_with(first)) {
        1
    } else {
        2
    })
}

fn label<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(|s| s.replace('_', " ")))
        .unwrap_or_default()
}

/// The first line of a message, shortened for one row.
fn snippet(body: &str) -> String {
    let line = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    let mut out: String = line.chars().take(140).collect();
    if line.chars().count() > 140 {
        out.push('…');
    }
    out
}

struct Ranked {
    rank: u8,
    hit: SearchHit,
}

fn take(kind: SearchKind, mut found: Vec<Ranked>, limit: usize, out: &mut GlobalSearchResults) {
    found.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| b.hit.at.cmp(&a.hit.at))
            .then_with(|| a.hit.title.cmp(&b.hit.title))
    });
    if found.len() > limit {
        out.truncated.push(kind);
        found.truncate(limit);
    }
    out.hits.extend(found.into_iter().map(|r| r.hit));
}

impl AppCore {
    /// Search everything the owner can open. An empty query finds nothing.
    pub async fn global_search(&self, q: GlobalSearchQuery) -> CoreResult<GlobalSearchResults> {
        self.search_shown(q, &ShownCompanies::All).await
    }

    /// Search the companies in `shown` only. A company outside it is "not
    /// found", like one that does not exist; records of no company are found
    /// only when every company is shown.
    pub(crate) async fn search_shown(
        &self,
        q: GlobalSearchQuery,
        shown: &ShownCompanies,
    ) -> CoreResult<GlobalSearchResults> {
        let text: String = q.text.trim().chars().take(MAX_QUERY_CHARS).collect();
        let limit = q
            .limit_per_kind
            .unwrap_or(DEFAULT_LIMIT_PER_KIND)
            .clamp(1, MAX_LIMIT_PER_KIND);
        let mut out = GlobalSearchResults {
            text: text.clone(),
            hits: Vec::new(),
            truncated: Vec::new(),
        };
        let words = words(&text);
        if words.is_empty() {
            return Ok(out);
        }

        let mut all_companies = self.org.list_companies().await?;
        all_companies.retain(|c| shown.has(Some(c.id)));
        if let Some(c) = q.company
            && !all_companies.iter().any(|x| x.id == c)
        {
            return Err(CoreError::NotFound {
                entity: "company",
                id: c.to_string(),
            });
        }
        let names: HashMap<CompanyId, String> = all_companies
            .iter()
            .map(|c| (c.id, c.name.clone()))
            .collect();
        let companies: Vec<&Company> = all_companies
            .iter()
            .filter(|c| q.company.is_none_or(|id| id == c.id))
            .collect();
        let company_hit = |id: CompanyId| (Some(id), names.get(&id).cloned());

        // Companies.
        let found = companies
            .iter()
            .filter_map(|c| {
                let rank = name_rank(&words, &c.name)?;
                Some(Ranked {
                    rank,
                    hit: SearchHit {
                        kind: SearchKind::Company,
                        title: c.name.clone(),
                        detail: (!c.description.is_empty()).then(|| snippet(&c.description)),
                        company_id: Some(c.id),
                        company_name: Some(c.name.clone()),
                        at: Some(c.updated_at),
                        target: SearchTarget::Company { id: c.id },
                    },
                })
            })
            .collect();
        take(SearchKind::Company, found, limit, &mut out);

        // Employees (retired ones too: their history is still worth finding).
        let mut employees: HashMap<EmployeeId, Employee> = HashMap::new();
        for c in &all_companies {
            for e in self.org.list_employees(c.id, true).await? {
                employees.insert(e.id, e);
            }
        }
        let found = employees
            .values()
            .filter(|e| q.company.is_none_or(|c| c == e.company_id))
            .filter_map(|e| {
                let rank = name_rank(&words, &format!("{} {}", e.name, e.title))?;
                let (company_id, company_name) = company_hit(e.company_id);
                let status = label(&e.status);
                Some(Ranked {
                    rank,
                    hit: SearchHit {
                        kind: SearchKind::Employee,
                        title: e.name.clone(),
                        detail: Some(if e.is_employed() {
                            e.title.clone()
                        } else {
                            format!("{}, {status}", e.title)
                        }),
                        company_id,
                        company_name,
                        at: Some(e.updated_at),
                        target: SearchTarget::Employee { id: e.id },
                    },
                })
            })
            .collect();
        take(SearchKind::Employee, found, limit, &mut out);

        // Tasks: the task engine's search, per company, most recently changed first.
        let mut found = Vec::new();
        for c in &companies {
            let tasks = self
                .tasks
                .search_tasks(
                    c.id,
                    &text,
                    &TaskFilter::default(),
                    TaskSort {
                        by: SortKey::Updated,
                        descending: true,
                    },
                )
                .await?;
            for t in tasks {
                let assignee = t
                    .assignee
                    .and_then(|a| employees.get(&a))
                    .map(|e| format!(", {}", e.name))
                    .unwrap_or_default();
                found.push(Ranked {
                    rank: name_rank(&words, &t.title).unwrap_or(3),
                    hit: SearchHit {
                        kind: SearchKind::Task,
                        detail: Some(format!("{}{assignee}", label(&t.status))),
                        title: t.title,
                        company_id: Some(c.id),
                        company_name: Some(c.name.clone()),
                        at: Some(t.updated_at),
                        target: SearchTarget::Task { id: t.id },
                    },
                });
            }
        }
        take(SearchKind::Task, found, limit, &mut out);

        // Projects.
        let mut found = Vec::new();
        for c in &companies {
            for p in self.tasks.list_projects(c.id).await? {
                let Some(rank) = name_rank(&words, &p.name)
                    .or_else(|| name_rank(&words, &p.description).map(|_| 3))
                else {
                    continue;
                };
                found.push(Ranked {
                    rank,
                    hit: SearchHit {
                        kind: SearchKind::Project,
                        title: p.name.clone(),
                        detail: Some(label(&p.status)),
                        company_id: Some(c.id),
                        company_name: Some(c.name.clone()),
                        at: Some(p.updated_at),
                        target: SearchTarget::Project { id: p.id },
                    },
                });
            }
        }
        take(SearchKind::Project, found, limit, &mut out);

        // The owner's AI Workspace conversations belong to no company.
        let found = self
            .conversations()
            .list()
            .await?
            .into_iter()
            .filter(|_| shown.has(None))
            .filter_map(|c| {
                let rank = name_rank(&words, &c.title)?;
                Some(Ranked {
                    rank,
                    hit: SearchHit {
                        kind: SearchKind::Conversation,
                        detail: Some(format!(
                            "AI Workspace, {} message{}",
                            c.message_count,
                            if c.message_count == 1 { "" } else { "s" }
                        )),
                        title: c.title,
                        company_id: None,
                        company_name: None,
                        at: Some(c.updated_at),
                        target: SearchTarget::Conversation { id: c.id },
                    },
                })
            })
            .collect();
        take(SearchKind::Conversation, found, limit, &mut out);

        // Messages, read as the owner, newest first.
        let comms = self.comms_reader();
        let mut query = SearchQuery::text(text.clone());
        // Fetch extra so that company scoping still leaves a full page.
        let scoped = q.company.is_some() || *shown != ShownCompanies::All;
        query.limit = ((limit + 1) * if scoped { 4 } else { 1 }) as u32;
        let messages = comms.search(Participant::Owner, &query).await?;
        let mut channels = HashMap::new();
        let mut found = Vec::new();
        for m in messages {
            if let std::collections::hash_map::Entry::Vacant(slot) = channels.entry(m.channel_id) {
                slot.insert(comms.get_channel(m.channel_id).await?);
            }
            let Some(channel) = channels.get(&m.channel_id).and_then(Option::as_ref) else {
                continue;
            };
            let author = match m.author {
                Participant::Owner => "You".to_string(),
                Participant::System => "System".to_string(),
                Participant::Person(_) => "Another person".to_string(),
                Participant::Employee(id) => employees
                    .get(&id)
                    .map(|e| e.name.clone())
                    .unwrap_or_else(|| "A former employee".into()),
            };
            let author_company = match m.author {
                Participant::Employee(id) => employees.get(&id).map(|e| e.company_id),
                _ => None,
            };
            let company = channel.company_id.or(author_company);
            if !shown.has(company) {
                continue;
            }
            if let Some(scope) = q.company
                && company != Some(scope)
            {
                continue;
            }
            let (where_, target) =
                channel_place(channel, channel_label(channel), company, m.author);
            let (company_id, company_name) = match company {
                Some(c) => company_hit(c),
                None => (None, None),
            };
            found.push(Ranked {
                rank: 0,
                hit: SearchHit {
                    kind: SearchKind::Message,
                    title: snippet(&m.body),
                    detail: Some(format!("{author} in {where_}")),
                    company_id,
                    company_name,
                    at: Some(m.created_at),
                    target,
                },
            });
        }
        take(SearchKind::Message, found, limit, &mut out);
        Ok(out)
    }

    /// A read-only handle on the message store for owner reads.
    fn comms_reader(&self) -> aai_comms::CommsService {
        aai_comms::CommsService::builder(
            self.db.clone(),
            self.bus.clone(),
            std::sync::Arc::new(crate::adapters::OrgDirectory::new(self.org.clone())),
        )
        .build()
    }
}

fn channel_label(channel: &aai_comms::Channel) -> String {
    if channel.name.trim().is_empty() {
        "a channel".into()
    } else {
        format!("#{}", channel.name)
    }
}

fn channel_place(
    channel: &aai_comms::Channel,
    name: String,
    company: Option<CompanyId>,
    author: Participant,
) -> (String, SearchTarget) {
    let by_author = match author {
        Participant::Employee(id) => SearchTarget::Employee { id },
        _ => SearchTarget::None,
    };
    match channel.kind {
        ChannelKind::Task(id) => ("a task discussion".into(), SearchTarget::Task { id }),
        ChannelKind::Project(id) => (name, SearchTarget::Project { id }),
        ChannelKind::Department(_) => (
            name,
            company.map_or(by_author, |company_id| SearchTarget::Departments {
                company_id,
            }),
        ),
        ChannelKind::Direct => ("a direct conversation".into(), by_author),
        ChannelKind::Team | ChannelKind::Announcements => {
            (name, SearchTarget::Channel { id: channel.id })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_must_all_occur_and_prefixes_rank_first() {
        let w = words("  Ada  LOVE ");
        assert_eq!(w, vec!["ada", "love"]);
        assert_eq!(name_rank(&w, "Ada Lovelace"), Some(0));
        assert_eq!(name_rank(&w, "Countess Ada Lovelace"), Some(1));
        assert_eq!(name_rank(&w, "Nevada Lovers"), Some(2));
        assert_eq!(name_rank(&w, "Ada Byron"), None);
        assert!(words("   ").is_empty());
    }

    #[test]
    fn snippets_are_one_short_line() {
        assert_eq!(snippet("\n\n  first line \nsecond"), "first line");
        let long = "x".repeat(200);
        assert_eq!(snippet(&long).chars().count(), 141);
    }

    #[tokio::test]
    async fn an_empty_query_finds_nothing() {
        let core = AppCore::open_in_memory().await.unwrap();
        let r = core
            .global_search(GlobalSearchQuery {
                text: "   ".into(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(r.hits.is_empty());
    }
}
