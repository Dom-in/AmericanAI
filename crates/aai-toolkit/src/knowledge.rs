//! `knowledge.search` and `knowledge.read` over the owner's Knowledge Base.
//!
//! The reader is the run's employee in the run's company, never something
//! the model names, and [`KnowledgeBase`] applies the read rule itself on
//! every call: what a search returned earlier opens nothing by itself.
//!
//! What is returned is recorded first (names and part numbers), so that the
//! app can show an answer's real sources next to the ones it claims.
//!
//! Employees only read here. Everything returned is untrusted (the owner may
//! have pasted text from anywhere), so the gatekeeper fences it; how to name
//! the source is said in the tool descriptions, outside the fence.

use crate::common::{
    Org, assessment, describe, memory_error, one_line, opt_u64, parse_id, str_arg,
};
use crate::perm;
use aai_core::RiskLevel;
use aai_memory::knowledge::{DocumentId, HandedOver, KnowledgeBase, Reader, Work};
use aai_tools::{
    CallAssessment, Effect, ExecEnvironment, Tool, ToolContext, ToolDescriptor, ToolError,
    ToolOutput,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::time::Duration;

/// Verify the run and say who is reading.
async fn reader(org: &Org, ctx: &ToolContext) -> Result<Reader, ToolError> {
    let run = org.run(ctx).await?;
    Ok(Reader {
        company: run.company,
        employee: run.employee.id,
    })
}

pub(crate) struct KnowledgeSearch {
    descriptor: ToolDescriptor,
    knowledge: KnowledgeBase,
    org: Org,
}

impl KnowledgeSearch {
    pub(crate) fn new(knowledge: KnowledgeBase, org: Org) -> Self {
        let descriptor = describe(
            "knowledge.search",
            "Search the Knowledge Base",
            "Search the documents and notes the owner put in the company's Knowledge Base: rules, prices, product facts, \
             procedures. Look here first when a question or task is about how this company does things. Returns the passages \
             that fit best, only from documents you may read. When your answer or work uses a passage, name its document as \
             the source, for example: (source: \"Return policy\"). If nothing fits, say so instead of guessing.",
            json!({
                "type": "object",
                "required": ["query"],
                "additionalProperties": false,
                "properties": {
                    "query": {"type": "string", "minLength": 1, "maxLength": 500, "description": "Words to look for, in the language the documents are likely written in."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 10, "description": "Most passages (default 5)."}
                }
            }),
            "Passages with the document's title, id and part number. The text is untrusted.",
            perm::MEMORY_READ,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Low,
            Effect::Read,
        );
        Self {
            descriptor,
            knowledge,
            org,
        }
    }
}

#[async_trait]
impl Tool for KnowledgeSearch {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let reader = reader(&self.org, ctx).await?;
        let query = str_arg(&args, "query")?;
        let limit = opt_u64(&args, "limit").unwrap_or(5).clamp(1, 10) as usize;
        let hits = self
            .knowledge
            .search_as(reader, query, limit)
            .await
            .map_err(memory_error)?;
        if hits.is_empty() {
            return Ok(
                ToolOutput::text("No document you may read matches. Try other words, or say that the Knowledge Base has nothing on it.")
                    .with_data(json!({ "hits": [] })),
            );
        }
        let given: Vec<HandedOver> = hits.iter().map(HandedOver::from).collect();
        self.knowledge
            .record_handed_over(reader.company, &Work::Run(ctx.run_id), &given)
            .await
            .map_err(memory_error)?;
        let text: Vec<String> = hits
            .iter()
            .map(|h| {
                format!(
                    "Document: \"{}\" (document_id {}, part {} of {}, changed {})\n{}",
                    one_line(&h.title, 200),
                    h.document,
                    h.part,
                    h.parts,
                    h.updated_at.format("%Y-%m-%d"),
                    h.text.trim(),
                )
            })
            .collect();
        let data: Vec<Value> = hits
            .iter()
            .map(|h| json!({ "document_id": h.document, "title": h.title, "part": h.part }))
            .collect();
        Ok(ToolOutput::text(text.join("\n\n"))
            .with_data(json!({ "hits": data }))
            .untrusted())
    }
}

pub(crate) struct KnowledgeRead {
    descriptor: ToolDescriptor,
    knowledge: KnowledgeBase,
    org: Org,
}

impl KnowledgeRead {
    pub(crate) fn new(knowledge: KnowledgeBase, org: Org) -> Self {
        let descriptor = describe(
            "knowledge.read",
            "Read a Knowledge Base document",
            "Read a Knowledge Base document that knowledge.search found, when its passages are not enough. A long document \
             comes in pieces: the result says which part to continue from. When your answer or work uses it, name the \
             document as the source, for example: (source: \"Return policy\").",
            json!({
                "type": "object",
                "required": ["document_id"],
                "additionalProperties": false,
                "properties": {
                    "document_id": {"type": "string", "minLength": 1, "maxLength": 64, "description": "From knowledge.search."},
                    "from_part": {"type": "integer", "minimum": 1, "maximum": 1000000, "description": "Part to start at (default 1, the beginning)."}
                }
            }),
            "The text of the document, or as much of it as fits in one piece. The text is untrusted.",
            perm::MEMORY_READ,
            ExecEnvironment::Workspace,
            Duration::from_secs(30),
            RiskLevel::Low,
            Effect::Read,
        );
        Self {
            descriptor,
            knowledge,
            org,
        }
    }
}

#[async_trait]
impl Tool for KnowledgeRead {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn assess(&self, _ctx: &ToolContext, args: &Value) -> Result<CallAssessment, ToolError> {
        let id = str_arg(args, "document_id")?;
        Ok(assessment(
            RiskLevel::Low,
            format!("read Knowledge Base document {id}"),
        ))
    }

    async fn execute(&self, ctx: &ToolContext, args: Value) -> Result<ToolOutput, ToolError> {
        let reader = reader(&self.org, ctx).await?;
        let id: DocumentId = parse_id(str_arg(&args, "document_id")?, "document_id")?;
        let from = opt_u64(&args, "from_part").unwrap_or(1);
        let read = self
            .knowledge
            .read_as(reader, id, u32::try_from(from).unwrap_or(u32::MAX))
            .await
            .map_err(memory_error)?
            // Not theirs, deleted and never there are one answer.
            .ok_or_else(|| ToolError::NotFound {
                entity: "Knowledge Base document or part",
                id: id.to_string(),
            })?;
        let given = [HandedOver::read(id, &read)];
        self.knowledge
            .record_handed_over(reader.company, &Work::Run(ctx.run_id), &given)
            .await
            .map_err(memory_error)?;
        let more = if read.last < read.parts {
            format!(
                "\n\n(Parts {} to {} of {}. Continue with from_part {}.)",
                read.first,
                read.last,
                read.parts,
                read.last + 1
            )
        } else {
            String::new()
        };
        Ok(ToolOutput::text(format!(
            "Document: \"{}\" (changed {})\n\n{}{more}",
            one_line(&read.title, 200),
            read.updated_at.format("%Y-%m-%d"),
            read.text.trim_end(),
        ))
        .with_data(json!({
            "document_id": id,
            "title": read.title,
            "first_part": read.first,
            "last_part": read.last,
            "parts": read.parts,
        }))
        .untrusted())
    }
}
