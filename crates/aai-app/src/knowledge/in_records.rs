//! The Knowledge Base in work records: which documents an answer or a run
//! was given, and keeping their text from people who may not open them.
//!
//! A run's record holds what its tools returned. People who may view the
//! company but not change it see only the documents for everyone, so for them
//! every result of a `knowledge.*` call is taken out of a run's record before
//! it leaves the application, whatever document it came from: who may read a
//! document can change after the work was done.

use crate::AppCore;
use aai_core::CoreResult;
use aai_core::id::{CompanyId, RunId};
use aai_gateway::{ContentPart, Message};
use aai_memory::knowledge::{Shown, Sources, Work};
use aai_runtime::ToolExecution;
use aai_security::{Action, Actor, Resource};
use serde_json::Value;
use std::collections::HashMap;

/// Stands where a result was. The screens put it into the owner's language
/// (`toolText` in `api-knowledge.ts`).
pub const NOT_SHOWN: &str = "[Knowledge Base text: shown only to people who manage the company]";

/// Results of a run that must not be shown.
#[derive(Default)]
pub(crate) struct Concealed {
    /// Tool name and, for a fetch, the call whose output it fetched.
    calls: HashMap<String, Call>,
}

enum Call {
    Knowledge,
    /// More of an earlier call's output (`aai_context::FETCH_TOOL_NAME`).
    FetchOf(String),
    Other,
}

fn kind(tool: &str, arguments: &Value) -> Call {
    let tool = tool.replace('.', "_");
    if tool.starts_with("knowledge_") {
        Call::Knowledge
    } else if tool == aai_context::FETCH_TOOL_NAME {
        Call::FetchOf(arguments["id"].as_str().unwrap_or_default().to_string())
    } else {
        Call::Other
    }
}

impl Concealed {
    /// Learn the calls made in `messages`.
    pub(crate) fn learn<'a>(&mut self, messages: impl IntoIterator<Item = &'a Message>) {
        for part in messages.into_iter().flat_map(|m| &m.content) {
            if let ContentPart::ToolCall {
                id,
                name,
                arguments,
            } = part
            {
                self.add(id, kind(name, arguments));
            }
        }
    }

    pub(crate) fn learn_executions(&mut self, executions: &[ToolExecution]) {
        for e in executions {
            self.add(&e.call_id, kind(&e.tool, &e.arguments));
        }
    }

    /// An id used twice counts as the more private of the two.
    fn add(&mut self, id: &str, call: Call) {
        if !matches!(self.calls.get(id), Some(Call::Knowledge)) && !matches!(call, Call::Other) {
            self.calls.insert(id.to_string(), call);
        } else {
            self.calls.entry(id.to_string()).or_insert(call);
        }
    }

    /// Whether the result of `id` is hidden. A fetch of something unknown is.
    fn hides(&self, id: &str) -> bool {
        let mut at = id;
        for step in 0..=self.calls.len() {
            match self.calls.get(at) {
                Some(Call::Knowledge) => return true,
                Some(Call::Other) => return false,
                Some(Call::FetchOf(earlier)) => at = earlier,
                None => return step > 0,
            }
        }
        true
    }

    pub(crate) fn conceal<'a>(&self, messages: impl IntoIterator<Item = &'a mut Message>) {
        for part in messages.into_iter().flat_map(|m| &mut m.content) {
            if let ContentPart::ToolResult {
                call_id, content, ..
            } = part
                && self.hides(call_id)
            {
                *content = NOT_SHOWN.into();
            }
        }
    }

    pub(crate) fn conceal_executions(&self, executions: &mut [ToolExecution]) {
        for e in executions {
            if self.hides(&e.call_id)
                && let Some(result) = &mut e.result
            {
                result.content = NOT_SHOWN.into();
            }
        }
    }
}

impl AppCore {
    /// How much of a company's documents its work records may show `actor`.
    pub(crate) async fn knowledge_in_records(
        &self,
        actor: &Actor,
        company: CompanyId,
    ) -> CoreResult<Shown> {
        let edits = self
            .security
            .authorize(actor, Action::CompanyUpdate, &Resource::Company(company))
            .await?;
        Ok(if edits.is_allowed() {
            Shown::All
        } else {
            Shown::WholeCompanyOnly
        })
    }

    /// What of a run's record `actor` must not be shown; `None` when it is
    /// all theirs to see. Every read that returns a run's tool results asks
    /// this. A run of no known company counts as somebody else's.
    pub(crate) async fn concealed_for(
        &self,
        actor: &Actor,
        run: RunId,
        company: Option<CompanyId>,
    ) -> CoreResult<Option<Concealed>> {
        if let Some(c) = company
            && self.knowledge_in_records(actor, c).await? == Shown::All
        {
            return Ok(None);
        }
        let store = self.engine.store();
        let mut concealed = Concealed::default();
        concealed.learn(&store.messages(run).await?);
        concealed.learn_executions(&store.executions(run).await?);
        for r in store.rewinds(run).await? {
            concealed.learn(r.archived.messages.iter().map(|m| &m.message));
            concealed.learn_executions(&r.archived.executions);
        }
        Ok(Some(concealed))
    }

    /// The documents handed over for each of `works`, for `actor`.
    pub(crate) async fn knowledge_sources(
        &self,
        actor: &Actor,
        company: CompanyId,
        works: &[Work],
    ) -> CoreResult<HashMap<Work, Sources>> {
        let shown = self.knowledge_in_records(actor, company).await?;
        Ok(self.knowledge().sources(company, works, shown).await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(id: &str, name: &str, arguments: Value) -> Message {
        let mut m = Message::assistant("");
        m.content = vec![ContentPart::ToolCall {
            id: id.into(),
            name: name.into(),
            arguments,
        }];
        m
    }

    #[test]
    fn knowledge_results_and_what_was_fetched_of_them_are_hidden() {
        let mut messages = vec![
            call("k", "knowledge_read", json!({})),
            Message::tool_result("k", "secret", false),
            call("f", "tools_fetch_output", json!({ "id": "k" })),
            Message::tool_result("f", "secret, continued", false),
            call("g", "tools_fetch_output", json!({ "id": "f" })),
            Message::tool_result("g", "secret again", false),
            call("u", "tools_fetch_output", json!({ "id": "cut off" })),
            Message::tool_result("u", "secret from before", false),
            call("loop", "tools_fetch_output", json!({ "id": "loop" })),
            Message::tool_result("loop", "secret loop", false),
            call("x", "fs_read", json!({})),
            Message::tool_result("x", "a file", false),
            call("y", "tools_fetch_output", json!({ "id": "x" })),
            Message::tool_result("y", "more of the file", false),
        ];
        let mut c = Concealed::default();
        c.learn(&messages);
        c.conceal(&mut messages);
        let text = serde_json::to_string(&messages).unwrap();
        assert!(!text.contains("secret"), "{text}");
        assert!(text.contains("a file") && text.contains("more of the file"));
        assert_eq!(text.matches(NOT_SHOWN).count(), 5);
    }
}
