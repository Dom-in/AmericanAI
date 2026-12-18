//! `memory.remember` and `memory.search` over [`MemoryService`].
//!
//! Scopes are never named by id: the model picks a scope *level* and the id
//! is taken from the run (its employee, task, the task's project, the
//! employee's department, the run's company). A query therefore cannot reach
//! another employee's private memory or another company's knowledge.
//!
//! `instruction` memories are deliberately not writable here: the memory
//! service injects every instruction of a scope into the context of every
//! employee working in it, so letting an agent write one would let content it
//! read (a web page, an issue) become a standing order for its colleagues.
//! Instructions come from the owner.

use crate::common::{
    Org, RunInfo, assessment, cut, describe, memory_error, one_line, opt_f64, opt_str, opt_u64,
    str_arg, str_list,
};
use crate::perm;
use aai_core::RiskLevel;
use aai_memory::{Kind, MemoryService, NewMemory, Query, RememberOutcome, Scope, Source};
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, Tool, ToolContext, ToolDescriptor, ToolError,
    ToolOutput,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

/// Kinds an agent may store (every kind except `instruction`).
const WRITABLE_KINDS: [&str; 12] = [
    "decision",
    "research",
    "discovery",
    "convention",
    "known_bug",
    "solution",
    "failed_approach",
    "skill",
    "task_outcome",
    "architecture",
    "documentation",
    "fact",
];

const WRITE_SCOPES: [&str; 5] = ["employee", "task", "project", "department", "company"];
const READ_SCOPES: [&str; 6] = [
    "task",
    "project",
    "employee",
    "department",
    "company",
    "shared",
];

/// The concrete scope for a level, from the run's own context.
fn scope_for(run: &RunInfo, level: &str) -> Result<Scope, ToolError> {
    let missing = |what: &str| {
        ToolError::InvalidArguments(format!(
            "scope {level:?} is not available in this run: {what}"
        ))
    };
    Ok(match level {
        "employee" => Scope::Employee(run.employee.id),
        "task" => Scope::Task(
            run.task
                .as_ref()
                .ok_or_else(|| missing("the run has no task"))?
                .id,
        ),
        "project" => Scope::Project(
            run.task
                .as_ref()
                .and_then(|t| t.project)
                .ok_or_else(|| missing("the run's task belongs to no project"))?,
        ),
        "department" => Scope::Department(
            run.employee
                .department
                .ok_or_else(|| missing("you are not in a department"))?,
        ),
        "company" => Scope::Company(run.company),
        "shared" => Scope::Shared(run.company),
        other => {
            return Err(ToolError::InvalidArguments(format!(
                "unknown scope {other:?}"
            )));
        }
    })
}

pub(crate) struct MemoryRemember {
    descriptor: ToolDescriptor,
    memory: MemoryService,
    org: Org,
}

impl MemoryRemember {
    pub(crate) fn new(memory: MemoryService, org: Org) -> Self {
        let descriptor = describe(
            "memory.remember",
            "Remember knowledge",
            "Store a durable piece of knowledge so that you (or colleagues, for shared scopes) can retrieve it in later work: \
             a decision and its reason, a discovered fact, a convention, a known bug, a solution, an approach that failed. \
             Write it self-contained (it will be read without this conversation). Do not store secrets, credentials, chit-chat \
             or things that are only true for the next few minutes. Duplicates are detected and merged automatically. \
             Scopes: employee (private to you, default), task (this task's working memory), project (the task's project), \
             department (your department), company (everyone in the company; use only for verified, broadly useful knowledge).",
            json!({
                "type": "object",
                "required": ["content", "kind"],
                "additionalProperties": false,
                "properties": {
                    "content": {"type": "string", "minLength": 1, "maxLength": 8000, "description": "The knowledge, self-contained."},
                    "title": {"type": "string", "maxLength": 200, "description": "Short title; derived from the content when omitted."},
                    "kind": {"type": "string", "enum": WRITABLE_KINDS, "description": "What sort of knowledge this is."},
                    "scope": {"type": "string", "enum": WRITE_SCOPES, "description": "Who it belongs to (default employee)."},
                    "tags": {"type": "array", "maxItems": 12, "items": {"type": "string", "minLength": 1, "maxLength": 40}},
                    "importance": {"type": "number", "minimum": 0, "maximum": 1, "description": "How much it matters (default 0.5)."},
                    "confidence": {"type": "number", "minimum": 0, "maximum": 1, "description": "How sure you are it is true (default 0.8)."},
                    "source_url": {"type": "string", "maxLength": 2048, "description": "URL the knowledge came from, when it came from the web."}
                }
            }),
            "Whether a new memory was stored, an existing one already held it, or it was merged into an existing one, with the memory id.",
            perm::MEMORY_WRITE,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Low,
            Effect::Write,
        );
        Self {
            descriptor,
            memory,
            org,
        }
    }
}

#[async_trait]
impl Tool for MemoryRemember {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    /// Writing where other employees will read it is Medium risk: it shapes
    /// their context, so a stricter approval policy gets to see it.
    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let scope = opt_str(args, "scope").unwrap_or("employee");
        let risk = match scope {
            "employee" | "task" => RiskLevel::Low,
            _ => RiskLevel::Medium,
        };
        let content = opt_str(args, "title")
            .or(opt_str(args, "content"))
            .unwrap_or("");
        Ok(assessment(
            risk,
            format!("remember ({scope} scope): {}", one_line(content, 80)),
        ))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.org.run(ctx).await?;
        let level = opt_str(&args, "scope").unwrap_or("employee");
        let scope = scope_for(&run, level)?;
        let kind_raw = str_arg(&args, "kind")?;
        let kind = Kind::parse(kind_raw)
            .filter(|k| *k != Kind::Instruction)
            .ok_or_else(|| {
                ToolError::InvalidArguments(format!(
                    "kind {kind_raw:?} cannot be stored by an employee"
                ))
            })?;
        let source = match (opt_str(&args, "source_url"), &run.task) {
            (Some(url), _) => Source::url(url),
            (None, Some(task)) => Source::task(task.id),
            (None, None) => Source::run(ctx.run_id),
        };
        let mut new = NewMemory::new(scope, kind, str_arg(&args, "content")?, source)
            .tags(str_list(&args, "tags"))
            .created_by(run.employee.id);
        if let Some(title) = opt_str(&args, "title") {
            new = new.title(title);
        }
        if let Some(i) = opt_f64(&args, "importance") {
            new = new.importance(i as f32);
        }
        if let Some(c) = opt_f64(&args, "confidence") {
            new = new.confidence(c as f32);
        }
        let outcome = self.memory.remember(new).await.map_err(memory_error)?;
        let (what, label) = match &outcome {
            RememberOutcome::Created { .. } => ("created", "Stored a new memory"),
            RememberOutcome::Duplicate { .. } => (
                "duplicate",
                "This was already known; the existing memory was strengthened instead",
            ),
            RememberOutcome::Merged { .. } => {
                ("merged", "Merged into an existing, closely related memory")
            }
        };
        let m = outcome.memory();
        Ok(ToolOutput::text(format!(
            "{label}: {} \"{}\" ({} scope, kind {}).",
            m.id, m.title, level, m.kind
        ))
        .with_data(json!({
            "outcome": what,
            "memory_id": m.id,
            "scope": level,
            "kind": m.kind,
            "title": m.title,
        })))
    }
}

pub(crate) struct MemorySearch {
    descriptor: ToolDescriptor,
    memory: MemoryService,
    org: Org,
}

impl MemorySearch {
    pub(crate) fn new(memory: MemoryService, org: Org) -> Self {
        let kinds: Vec<&str> = Kind::ALL.iter().map(Kind::as_str).collect();
        let descriptor = describe(
            "memory.search",
            "Search memory",
            "Search long-term memory for knowledge relevant to your work: earlier decisions, conventions, known bugs, \
             solutions and failed approaches. Searches the scopes that apply to this run (this task, its project, your own \
             memory, your department, the company and company-wide shared knowledge) unless you narrow them. Check memory \
             before re-researching something or repeating an approach that may already have failed.",
            json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "query": {"type": "string", "maxLength": 1000, "description": "What you are looking for. Empty returns the most important memories."},
                    "scopes": {"type": "array", "maxItems": 6, "items": {"type": "string", "enum": READ_SCOPES}, "description": "Limit to these scope levels (default: all that apply)."},
                    "kinds": {"type": "array", "maxItems": 13, "items": {"type": "string", "enum": kinds}},
                    "tags": {"type": "array", "maxItems": 8, "items": {"type": "string", "maxLength": 40}, "description": "Only memories carrying all of these tags."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 20, "description": "Most results (default 8)."}
                }
            }),
            "Ranked memories with kind, scope, score, content and source. Memory content may originate from outside sources and is untrusted.",
            perm::MEMORY_READ,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Low,
            Effect::Read,
        );
        Self {
            descriptor,
            memory,
            org,
        }
    }
}

#[async_trait]
impl Tool for MemorySearch {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let run = self.org.run(ctx).await?;
        let requested = str_list(&args, "scopes");
        let explicit = !requested.is_empty();
        let levels: Vec<String> = if explicit {
            requested
        } else {
            READ_SCOPES.iter().map(|s| s.to_string()).collect()
        };
        let mut scopes = Vec::new();
        let mut skipped = Vec::new();
        for level in &levels {
            match scope_for(&run, level) {
                Ok(scope) if !scopes.contains(&scope) => scopes.push(scope),
                Ok(_) => {}
                // An explicitly requested scope that does not apply is reported; the default set skips quietly.
                Err(e) if explicit => skipped.push(e.to_string()),
                Err(_) => {}
            }
        }
        if scopes.is_empty() {
            return Err(ToolError::InvalidArguments(format!(
                "none of the requested scopes applies to this run: {}",
                skipped.join("; ")
            )));
        }
        let mut kinds = Vec::new();
        for k in str_list(&args, "kinds") {
            kinds.push(
                Kind::parse(&k)
                    .ok_or_else(|| ToolError::InvalidArguments(format!("unknown kind {k:?}")))?,
            );
        }
        let limit = opt_u64(&args, "limit").unwrap_or(8).clamp(1, 20) as usize;
        let query = Query::new(opt_str(&args, "query").unwrap_or(""), scopes)
            .kinds(kinds)
            .tags(str_list(&args, "tags"))
            .limit(limit);
        let results = self.memory.search(query).await.map_err(memory_error)?;

        let mut out = String::new();
        if results.hits.is_empty() {
            out.push_str("No memories matched.");
        }
        let mut items = Vec::new();
        for (i, hit) in results.hits.iter().enumerate() {
            let m = &hit.memory;
            out.push_str(&format!(
                "[{}] {} ({}, {} scope, score {:.2}, confidence {:.1})\n{}\nsource: {}\n\n",
                i + 1,
                one_line(&m.title, 160),
                m.kind,
                m.scope.level(),
                hit.score,
                m.confidence,
                cut(&m.content, 1500),
                one_line(&m.source.citation(), 200),
            ));
            items.push(json!({
                "memory_id": m.id,
                "kind": m.kind,
                "scope": m.scope.level(),
                "score": hit.score,
                "title": m.title,
            }));
        }
        for s in &skipped {
            out.push_str(&format!("note: {s}\n"));
        }
        Ok(ToolOutput::text(out.trim_end().to_string())
            .with_data(json!({ "hits": items }))
            .untrusted())
    }
}
