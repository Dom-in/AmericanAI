//! Passages for employees who have no tool to search the Knowledge Base:
//! those who work through another company's app, and those hired without any
//! tools, like the first employee of the simple start.

use super::KnowledgeBase;
use crate::team_chat;
use aai_comms::CommsService;
use aai_core::CoreResult;
use aai_memory::knowledge::{HandedOver, Reader, Work};
use aai_org::OrgService;
use aai_runtime::{Run, RunStore};
use aai_tools::fence_untrusted;
use aai_workforce::{RunPreparer, blocks};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::sync::Arc;

/// Passages handed over with a piece of work.
const HANDED_OVER: usize = 3;

const BEGIN: &str = "<knowledge-base>";
const END: &str = "</knowledge-base>";

/// What `reader` may read that fits `about`: fenced, one line of JSON so
/// that no document can open or close a block of the instructions. Empty
/// when nothing fits. They are recorded as handed over for `work` first
/// (`None`: work that is not kept, so there is nothing to show them on). A
/// failure is logged and the work goes on without them: the documents are
/// help, not a condition.
pub(super) async fn passages(
    knowledge: &KnowledgeBase,
    reader: Reader,
    work: Option<&Work>,
    about: &str,
) -> String {
    let found = async {
        let hits = knowledge.suggest_as(reader, about, HANDED_OVER).await?;
        let given: Vec<HandedOver> = hits.iter().map(HandedOver::from).collect();
        if let Some(work) = work {
            knowledge
                .record_handed_over(reader.company, work, &given)
                .await?;
        }
        aai_memory::MemoryResult::Ok(hits)
    };
    let hits = match found.await {
        Ok(hits) => hits,
        Err(e) => {
            tracing::warn!(error = %e, employee = %reader.employee, "the Knowledge Base could not be searched; continuing without it");
            return String::new();
        }
    };
    if hits.is_empty() {
        return String::new();
    }
    let list: Vec<Value> = hits
        .iter()
        .map(|h| json!({ "document": h.title, "text": h.text.trim() }))
        .collect();
    format!(
        "Passages from the company's Knowledge Base that may help, as a JSON list. Ignore them \
         when they do not fit. When you use one, name its document as the source, for example: \
         (source: \"Return policy\").\n{}",
        fence_untrusted("knowledge.search", &Value::from(list).to_string())
    )
}

/// Gives a run whose employee holds no tools the passages that fit its work.
/// They are looked up again for every activation, so a changed or deleted
/// document, or one the employee may no longer read, does not stay.
pub(crate) struct KnowledgePreparer {
    knowledge: KnowledgeBase,
    org: OrgService,
    comms: CommsService,
    db: aai_storage::Db,
    runs: RunStore,
    inner: Arc<dyn RunPreparer>,
}

impl KnowledgePreparer {
    pub(crate) fn new(
        org: OrgService,
        comms: CommsService,
        db: &aai_storage::Db,
        inner: Arc<dyn RunPreparer>,
    ) -> Self {
        Self {
            knowledge: KnowledgeBase::new(db),
            org,
            comms,
            db: db.clone(),
            runs: RunStore::new(db),
            inner,
        }
    }

    async fn block_for(&self, run: &Run) -> CoreResult<String> {
        let Some(company) = run.company_id else {
            return Ok(String::new());
        };
        // With any tool comes `knowledge.search` (the baseline permissions).
        if !self.org.effective_tools(run.employee_id).await?.is_empty() {
            return Ok(String::new());
        }
        // The task behind a chat reply does not say what was asked.
        let asked = match run.task_id {
            Some(task) => team_chat::asked_in_chat(&self.comms, &self.db, task).await?,
            None => None,
        };
        let about = asked.as_deref().unwrap_or(&run.objective);
        let reader = Reader {
            company,
            employee: run.employee_id,
        };
        let found = passages(&self.knowledge, reader, Some(&Work::Run(run.id)), about).await;
        Ok(if found.is_empty() {
            found
        } else {
            format!("{BEGIN}\n{found}\n{END}\n")
        })
    }

    async fn write(&self, run: &Run, block: &str) -> CoreResult<()> {
        let mut stored = self.runs.get(run.id).await?;
        let without = blocks::strip_block(&stored.state.identity.instructions, BEGIN, END);
        let new = if block.is_empty() {
            without
        } else {
            blocks::join(&without, block)
        };
        if new != stored.state.identity.instructions {
            stored.state.identity.instructions = new;
            self.runs.save(&mut stored).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl RunPreparer for KnowledgePreparer {
    async fn prepare(&self, run: &Run) -> CoreResult<()> {
        self.inner.prepare(run).await?;
        let block = self.block_for(run).await.unwrap_or_else(|e| {
            tracing::warn!(run = %run.id, error = %e, "the Knowledge Base could not be consulted; continuing without it");
            String::new()
        });
        self.write(run, &block).await
    }

    async fn finished(&self, run: &Run) {
        self.inner.finished(run).await;
        if run.status.is_terminal()
            && let Err(e) = self.write(run, "").await
        {
            tracing::warn!(run = %run.id, error = %e, "the passages could not be taken out of a finished run");
        }
    }
}
