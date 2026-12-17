//! Context assembly: pick the memories an employee needs for a task and pack
//! them into a prompt block that fits a token budget.

use crate::error::{MemoryError, MemoryResult};
use crate::model::{Kind, Memory, MemoryId, Scope};
use crate::search::Query;
use crate::service::{MemoryService, now};
use crate::store::Filter;
use crate::text;
use aai_core::id::{CompanyId, DepartmentId, EmployeeId, ProjectId, TaskId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Who is working on what, and how much room the memory block may take.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContextRequest {
    pub employee: Option<EmployeeId>,
    pub department: Option<DepartmentId>,
    pub company: Option<CompanyId>,
    pub project: Option<ProjectId>,
    pub task: Option<TaskId>,
    /// What the employee is about to do (task title and description work well).
    pub query: String,
    /// Upper bound for the rendered block, in estimated tokens (characters / 4, rounded up).
    pub token_budget: usize,
}

impl ContextRequest {
    /// The applicable scopes in priority order: task, project, employee,
    /// department, company, organisation-wide shared.
    pub fn scopes(&self) -> Vec<Scope> {
        let mut scopes = Vec::new();
        if let Some(t) = self.task {
            scopes.push(Scope::Task(t));
        }
        if let Some(p) = self.project {
            scopes.push(Scope::Project(p));
        }
        if let Some(e) = self.employee {
            scopes.push(Scope::Employee(e));
        }
        if let Some(d) = self.department {
            scopes.push(Scope::Department(d));
        }
        if let Some(c) = self.company {
            scopes.push(Scope::Company(c));
            scopes.push(Scope::Shared(c));
        }
        scopes
    }
}

/// Why a memory is in the context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextReason {
    /// A standing instruction that applies to one of the request's scopes.
    Instruction,
    /// Retrieved as relevant to the query.
    Relevant,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextItem {
    pub memory: Memory,
    pub reason: ContextReason,
    /// Retrieval score, for `Relevant` items.
    pub score: Option<f32>,
}

/// The assembled context.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextPack {
    /// Selected memories in the order they are rendered.
    pub items: Vec<ContextItem>,
    /// Ready-to-insert prompt block; every item cites its source. Empty when nothing was selected.
    pub prompt: String,
    /// `estimate_tokens(prompt)`; never greater than the request's budget.
    pub estimated_tokens: usize,
    /// Applicable instructions that did not fit the budget. Non-zero means the
    /// budget is too small for this employee's standing instructions.
    pub omitted_instructions: usize,
    /// Relevant memories found but left out for lack of room.
    pub omitted_relevant: usize,
}

const HEADER: &str = "# Memory\n";
const INSTRUCTIONS_HEADING: &str = "## Standing instructions\n";
const KNOWLEDGE_HEADING: &str = "## Relevant knowledge\n";
/// How many relevant memories are considered for packing.
const RELEVANT_CANDIDATES: usize = 60;

impl MemoryService {
    /// Assemble the memory context for a piece of work.
    ///
    /// * Every live `Instruction` memory of the applicable scopes is included
    ///   first, closest scope first then by importance - instructions do not
    ///   depend on the query.
    /// * Then the memories most relevant to `query` across the applicable
    ///   scopes, ranked with `context_weights` (closer scopes win ties and
    ///   near-ties: task > project > employee > department > company > shared).
    /// * The same knowledge stored in several scopes appears once, from the
    ///   closest scope.
    /// * Items are packed greedily into `token_budget`; an item that does not
    ///   fit whole is skipped (never truncated) and smaller ones may still be
    ///   added. The rendered block never exceeds the budget.
    ///
    /// Access is recorded for the memories selected.
    pub async fn context_for(&self, request: ContextRequest) -> MemoryResult<ContextPack> {
        let scopes = request.scopes();
        if scopes.is_empty() {
            return Err(MemoryError::Invalid(
                "a context request must name at least one of task, project, employee, department or company".into(),
            ));
        }
        let now = now();

        let kinds = [Kind::Instruction];
        let filter = Filter {
            scopes: &scopes,
            kinds: &kinds,
            tags: &[],
            include_superseded: false,
            include_expired: false,
            now,
        };
        let mut instructions = self.store.all(&filter).await?;
        let position = |m: &Memory| {
            scopes
                .iter()
                .position(|s| *s == m.scope)
                .unwrap_or(usize::MAX)
        };
        instructions.sort_by(|a, b| {
            position(a)
                .cmp(&position(b))
                .then(b.importance.total_cmp(&a.importance))
                .then(a.created_at.cmp(&b.created_at))
                .then(a.id.cmp(&b.id))
        });

        let query = Query::new(request.query.clone(), scopes.clone()).limit(RELEVANT_CANDIDATES);
        let relevant = self
            .search_at(&query, self.config.context_weights, now)
            .await?;

        let mut packer = Packer::new(request.token_budget);
        let mut seen_ids: HashSet<MemoryId> = HashSet::new();
        let mut seen_content: HashSet<String> = HashSet::new();
        let mut omitted_instructions = 0;
        let mut omitted_relevant = 0;

        for m in instructions {
            if !seen_ids.insert(m.id) || !seen_content.insert(text::content_hash(&m.content)) {
                continue;
            }
            if !packer.push(m, ContextReason::Instruction, None) {
                omitted_instructions += 1;
            }
        }
        for hit in relevant.hits {
            if !seen_ids.insert(hit.memory.id)
                || !seen_content.insert(text::content_hash(&hit.memory.content))
            {
                continue;
            }
            if !packer.push(hit.memory, ContextReason::Relevant, Some(hit.score)) {
                omitted_relevant += 1;
            }
        }

        let (items, prompt) = packer.finish();
        let ids: Vec<MemoryId> = items.iter().map(|i| i.memory.id).collect();
        self.store.record_access(&ids, now).await?;
        let estimated_tokens = text::estimate_tokens(&prompt);
        Ok(ContextPack {
            items,
            prompt,
            estimated_tokens,
            omitted_instructions,
            omitted_relevant,
        })
    }
}

/// Greedy budgeted renderer. Tracks the exact character count of the block it
/// would produce, so the budget holds by construction.
struct Packer {
    max_chars: usize,
    used_chars: usize,
    instructions: Vec<(ContextItem, String)>,
    knowledge: Vec<(ContextItem, String)>,
}

impl Packer {
    fn new(token_budget: usize) -> Self {
        Self {
            // estimate_tokens(s) = ceil(chars / 4) <= budget  <=>  chars <= budget * 4.
            max_chars: token_budget.saturating_mul(4),
            used_chars: 0,
            instructions: Vec::new(),
            knowledge: Vec::new(),
        }
    }

    /// Add an item if the whole block still fits. Returns whether it was added.
    fn push(&mut self, memory: Memory, reason: ContextReason, score: Option<f32>) -> bool {
        let line = render_item(&memory);
        let section = match reason {
            ContextReason::Instruction => &self.instructions,
            ContextReason::Relevant => &self.knowledge,
        };
        let mut cost = line.chars().count();
        if section.is_empty() {
            cost += match reason {
                ContextReason::Instruction => INSTRUCTIONS_HEADING.chars().count(),
                ContextReason::Relevant => KNOWLEDGE_HEADING.chars().count(),
            };
        }
        if self.used_chars == 0 {
            cost += HEADER.chars().count();
        }
        if self.used_chars + cost > self.max_chars {
            return false;
        }
        self.used_chars += cost;
        let item = ContextItem {
            memory,
            reason,
            score,
        };
        match reason {
            ContextReason::Instruction => self.instructions.push((item, line)),
            ContextReason::Relevant => self.knowledge.push((item, line)),
        }
        true
    }

    fn finish(self) -> (Vec<ContextItem>, String) {
        let mut items = Vec::new();
        let mut prompt = String::new();
        if self.instructions.is_empty() && self.knowledge.is_empty() {
            return (items, prompt);
        }
        prompt.push_str(HEADER);
        for (heading, section) in [
            (INSTRUCTIONS_HEADING, self.instructions),
            (KNOWLEDGE_HEADING, self.knowledge),
        ] {
            if section.is_empty() {
                continue;
            }
            prompt.push_str(heading);
            for (item, line) in section {
                prompt.push_str(&line);
                items.push(item);
            }
        }
        debug_assert_eq!(prompt.chars().count(), self.used_chars);
        (items, prompt)
    }
}

/// One rendered memory, newline-terminated:
/// `- [kind | scope-level] Title: content (source: kind reference; +N more)`.
/// Continuation lines of multi-line content are indented under the bullet.
fn render_item(m: &Memory) -> String {
    let content = m
        .content
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n  ");
    let body = if m.title.is_empty()
        || text::normalise(&m.content).starts_with(&text::normalise(&m.title))
    {
        content
    } else {
        format!("{}: {content}", m.title)
    };
    let more = m.additional_sources.len();
    let citation = if more == 0 {
        m.source.citation()
    } else {
        format!("{}; +{more} more", m.source.citation())
    };
    format!(
        "- [{} | {}] {body} (source: {citation})\n",
        m.kind.as_str(),
        m.scope.level()
    )
}
