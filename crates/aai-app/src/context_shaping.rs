//! Keeps agent-run requests small: the application's [`RequestShaper`],
//! built on `aai-context` (see `crates/aai-context/WIRING.md`).
//!
//! Per request, each step guarded by its [`ContextPolicy`] flag:
//! 1. long tool outputs are cut to head + tail with a note, and the rest is
//!    one `tools_fetch_output` call away (the full output stays in the run
//!    store);
//! 2. history over budget is compacted into one fenced summary (the stored
//!    transcript is never changed), and so is everything before the point
//!    where the owner pressed "Compact now";
//! 3. a repeated tool result identical to an earlier one becomes a short
//!    "unchanged since turn N" note;
//! 4. only the tools the run is using are sent, with `tools_more` to load
//!    the rest (never a tool the employee was not offered);
//! 5. tools are put in a stable order and prompt-cache marks are set
//!    (encoded by providers that take them, ignored by the rest).
//!
//! All of it shapes what is sent; nothing in the run's record is rewritten.

use aai_context::{
    CacheCapability, CacheInput, ContextPolicy, DigestSummariser, Entry, EntryKind,
    FETCH_TOOL_NAME, HeuristicCounter, MORE_TOOL_NAME, ReadOutcome, ReadTracker, TokenCounter,
    ToolEntry, ToolNeeds, compact_through, compaction_boundary, fetch_slice, plan_cache,
    resolve_more_request, select_tools, shape_tool_output, step_caps, truncate_output,
};
use aai_core::id::RunId;
use aai_gateway::{
    ChatRequest, ContentPart, Message, ModelInfo, Role, ToolSpec, anthropic_min_cache_tokens,
};
use aai_runtime::{CompactionOffer, RequestShaper, Run, trailing_progress};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;

/// Runtime tools that are always sent when present (never trimmed away).
const ALWAYS: [&str; 3] = ["record_progress", "report_blocker", FETCH_TOOL_NAME];
/// Tool results shorter than this are left alone by the repeat-read note.
const MIN_DEDUPE_BYTES: usize = 512;
/// How many distinct recently used tools count as the run's working set.
const RECENT_TOOLS: usize = 12;

/// "Compact now" is offered when it frees at least this many estimated
/// tokens. Less is not worth it: a changed history also loses the provider's
/// prompt cache once.
const MIN_FREED: u32 = 500;

/// Settings key of the owner's [`ContextPolicy`] (every field defaulted).
pub const SETTING_CONTEXT_POLICY: &str = "context.policy";

/// The stored policy, or the defaults. A stored value that no longer parses
/// is reported and the defaults are used.
pub(crate) async fn load_policy(db: &aai_storage::Db) -> aai_core::CoreResult<ContextPolicy> {
    match db.settings().get(SETTING_CONTEXT_POLICY).await {
        Ok(v) => Ok(v.unwrap_or_default()),
        Err(aai_storage::StorageError::Json(e)) => {
            tracing::warn!(error = %e, "stored context policy is invalid; using the defaults");
            Ok(ContextPolicy::default())
        }
        Err(e) => Err(e.into()),
    }
}

pub struct ContextShaper {
    policy: ContextPolicy,
    /// The tools last offered to each run, so `tools_more` can say what it
    /// loaded. Only names the run was already offered.
    offered: Mutex<HashMap<RunId, Vec<ToolEntry>>>,
}

/// The map only caches what was offered; a panic elsewhere cannot leave it
/// half-written in a way that matters, so a poisoned lock is still used.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl ContextShaper {
    pub fn new(policy: ContextPolicy) -> Self {
        Self {
            policy,
            offered: Mutex::default(),
        }
    }
}

/// Tool name and arguments of every call in the transcript, by call id.
fn calls(transcript: &[Message]) -> HashMap<&str, (&str, &Value)> {
    transcript
        .iter()
        .flat_map(|m| &m.content)
        .filter_map(|p| match p {
            ContentPart::ToolCall {
                id,
                name,
                arguments,
            } => Some((id.as_str(), (name.as_str(), arguments))),
            _ => None,
        })
        .collect()
}

/// The group of a tool: its name up to the first `_` or `.`.
fn group(name: &str) -> String {
    name.split(['_', '.']).next().unwrap_or(name).to_string()
}

impl ContextShaper {
    /// Step 1: filter cargo/git output and cut long tool outputs. Results of
    /// the fetch tool are pages already bounded by their own `max_bytes`,
    /// and are left as they are.
    fn truncate(&self, transcript: &[Message]) -> Vec<Message> {
        let by_id = calls(transcript);
        transcript
            .iter()
            .map(|m| {
                let mut m = m.clone();
                for p in &mut m.content {
                    if let ContentPart::ToolResult {
                        call_id, content, ..
                    } = p
                    {
                        let (tool, args) = by_id.get(call_id.as_str()).copied().unzip();
                        let (tool, limits) = (tool.unwrap_or(""), &self.policy.output_limits);
                        if tool == FETCH_TOOL_NAME {
                            continue;
                        }
                        *content = match args {
                            // Cargo and git output: noise removed first.
                            Some(args) if self.policy.filter_commands => {
                                shape_tool_output(tool, args, call_id, content, limits).text
                            }
                            _ => truncate_output(tool, call_id, content, limits).text,
                        };
                    }
                }
                m
            })
            .collect()
    }

    /// Step 2: compaction. The first message (the run's instruction) is
    /// pinned; messages before `through` are summarised whatever their size
    /// (the owner asked). On a summariser error the history is sent as it is.
    fn compact(&self, run: &Run, view: Vec<Message>, through: usize) -> Vec<Message> {
        let window = run
            .state
            .current_model
            .as_ref()
            .and_then(|m| m.context_window);
        let mut settings = self.policy.compaction(window);
        if !self.policy.compact_history {
            // Automatic compaction is off: only what the owner asked for.
            settings.budget_tokens = u32::MAX;
        }
        match compact_through(
            &entries(&view),
            through,
            &settings,
            &HeuristicCounter,
            &DigestSummariser::default(),
        ) {
            Ok(Some(c)) => c.entries.into_iter().map(|e| e.message).collect(),
            Ok(None) => view,
            Err(e) => {
                tracing::warn!(run = %run.id, error = %e, "history compaction skipped");
                view
            }
        }
    }

    /// Step 3: identical repeated results become a note. Runs after
    /// compaction, so a note never points at a turn that was summarised.
    fn dedupe(view: Vec<Message>) -> Vec<Message> {
        let by_id: HashMap<String, (String, String)> = calls(&view)
            .into_iter()
            .map(|(id, (n, a))| (id.to_string(), (n.to_string(), a.to_string())))
            .collect();
        let mut tracker = ReadTracker::new();
        let mut turn = 0u32;
        let mut out = Vec::with_capacity(view.len());
        for mut m in view {
            if m.role == Role::Assistant {
                turn += 1;
            }
            for p in &mut m.content {
                let ContentPart::ToolResult {
                    call_id,
                    content,
                    is_error: false,
                } = p
                else {
                    continue;
                };
                let Some((name, args)) = by_id.get(call_id.as_str()) else {
                    continue;
                };
                if content.len() < MIN_DEDUPE_BYTES || name == FETCH_TOOL_NAME {
                    continue;
                }
                let key = format!("{name} {args}");
                let outcome = tracker.record(&key, None, content.as_bytes(), turn);
                if let (ReadOutcome::Unchanged { .. }, Some(note)) =
                    (outcome, outcome.note(&format!("the result of {name}")))
                {
                    *content = note;
                }
            }
            out.push(m);
        }
        out
    }
}

/// The transcript as compaction entries, the run's instruction pinned.
fn entries(view: &[Message]) -> Vec<Entry> {
    view.iter()
        .enumerate()
        .map(|(i, m)| {
            if i == 0 {
                Entry::pinned(m.clone(), EntryKind::Task)
            } else {
                Entry::turn(m.clone())
            }
        })
        .collect()
}

/// How far the owner had the run's messages condensed (0: not at all).
fn condensed_through(run: &Run) -> usize {
    run.state.compaction.map_or(0, |c| c.messages as usize)
}

impl ContextShaper {
    /// Steps 1 to 3, with everything before `through` condensed.
    fn view(&self, run: &Run, transcript: &[Message], through: usize) -> Vec<Message> {
        let mut view = if self.policy.truncate_outputs {
            self.truncate(transcript)
        } else {
            transcript.to_vec()
        };
        if self.policy.compact_history || through > 0 {
            view = self.compact(run, view, through);
        }
        if self.policy.dedupe_reads {
            view = Self::dedupe(view);
        }
        view
    }
}

impl RequestShaper for ContextShaper {
    fn transcript(&self, run: &Run, transcript: &[Message]) -> Vec<Message> {
        self.view(run, transcript, condensed_through(run))
    }

    fn compaction_offer(&self, run: &Run, transcript: &[Message]) -> Option<CompactionOffer> {
        // Shaping maps messages one to one before compaction, so a position
        // in the stored transcript is the same in the view.
        let through = compaction_boundary(&entries(transcript), self.policy.keep_latest_units);
        if through <= condensed_through(run) {
            return None;
        }
        let size = |ms: &[Message]| HeuristicCounter.count_messages(ms).tokens;
        let now = size(&self.transcript(run, transcript));
        let then = size(&self.view(run, transcript, through));
        let frees_tokens = now.saturating_sub(then);
        (frees_tokens >= MIN_FREED).then_some(CompactionOffer {
            messages: u32::try_from(through).ok()?,
            frees_tokens,
        })
    }

    fn request(&self, run: &Run, transcript: &[Message], mut req: ChatRequest) -> ChatRequest {
        let cut_in_view = req.messages.iter().flat_map(|m| &m.content).any(|p| {
            matches!(p, ContentPart::ToolResult { content, .. } if content.contains(FETCH_TOOL_NAME))
        });
        let entries: Vec<ToolEntry> = req
            .tools
            .iter()
            .filter(|t| t.name != MORE_TOOL_NAME)
            .filter(|t| t.name != FETCH_TOOL_NAME || cut_in_view)
            .map(|t| ToolEntry {
                spec: t.clone(),
                groups: vec![group(&t.name)],
                always: ALWAYS.contains(&t.name.as_str()),
            })
            .collect();
        if !req.tools.is_empty() {
            req.tools = if self.policy.trim_tools {
                let needs = needs(&entries, transcript);
                let sel = select_tools(&entries, &needs, self.policy.max_tools);
                sel.send.into_iter().chain(sel.more_tool).collect()
            } else {
                entries.iter().map(|e| e.spec.clone()).collect()
            };
            lock(&self.offered).insert(run.id, entries);
        }
        if self.policy.prompt_cache {
            let cap = CacheCapability::ExplicitBreakpoints {
                max_breakpoints: 4,
                min_tokens: anthropic_min_cache_tokens(&req.model),
            };
            // The runtime's progress notes change every step: cache marks
            // go before them, and they stay last.
            let mut history = std::mem::take(&mut req.messages);
            let notes = history.split_off(history.len() - trailing_progress(&history));
            let plan = plan_cache(
                &CacheInput {
                    system: req.system.take(),
                    tools: std::mem::take(&mut req.tools),
                    pinned: vec![],
                    history,
                },
                cap,
                &HeuristicCounter,
            );
            req.system = plan.system;
            req.tools = plan.tools;
            req.messages = plan.messages;
            req.messages.extend(notes);
            req.cache_breakpoints = plan.breakpoints.iter().map(|b| b.at).collect();
        }
        if self.policy.cap_outputs && req.max_tokens.is_none() {
            req.max_tokens = output_cap(&self.policy, run, &req);
        }
        req
    }

    fn runtime_tools(&self, _run: &Run) -> Vec<ToolSpec> {
        let mut out = Vec::new();
        if self.policy.trim_tools {
            out.push(more_spec());
        }
        if self.policy.truncate_outputs {
            out.push(fetch_spec());
        }
        out
    }

    fn answer(
        &self,
        run: &Run,
        transcript: &[Message],
        tool: &str,
        args: &Value,
    ) -> Option<String> {
        match tool {
            MORE_TOOL_NAME => {
                let offered = lock(&self.offered)
                    .get(&run.id)
                    .cloned()
                    .unwrap_or_default();
                let names = resolve_more_request(&offered, args);
                Some(if names.is_empty() {
                    "None of those tools are available to you.".into()
                } else {
                    format!("Loaded for your next turn: {}.", names.join(", "))
                })
            }
            FETCH_TOOL_NAME => Some(fetch(&self.policy, transcript, args)),
            _ => None,
        }
    }
}

/// Step 6: `max_tokens` for the run's purpose. A request that offers tools
/// gets at least the tool-step cap, so a tool call's arguments are not cut
/// off. Clamped to the room left in the model's context window when known.
fn output_cap(policy: &ContextPolicy, run: &Run, req: &ChatRequest) -> Option<u32> {
    let mut model = ModelInfo::basic(req.model.clone());
    model.context_window = run
        .state
        .current_model
        .as_ref()
        .and_then(|m| m.context_window);
    let purpose = run.state.needs.task_kind.as_deref();
    step_caps(
        purpose,
        !req.tools.is_empty(),
        &policy.output_caps,
        &model,
        Some(req.estimate_tokens()),
    )
    .map(|c| c.max_tokens)
}

/// Recently used tools (most recent first), their groups, and the tools the
/// model asked for through `tools_more`.
fn needs(entries: &[ToolEntry], transcript: &[Message]) -> ToolNeeds {
    let mut needs = ToolNeeds::default();
    for p in transcript.iter().rev().flat_map(|m| m.content.iter().rev()) {
        let ContentPart::ToolCall {
            name, arguments, ..
        } = p
        else {
            continue;
        };
        if name == MORE_TOOL_NAME {
            for n in resolve_more_request(entries, arguments) {
                if !needs.requested.contains(&n) {
                    needs.requested.push(n);
                }
            }
        } else if needs.recently_used.len() < RECENT_TOOLS && !needs.recently_used.contains(name) {
            needs.recently_used.push(name.clone());
            let g = group(name);
            if !needs.groups.contains(&g) {
                needs.groups.push(g);
            }
        }
    }
    needs
}

/// A page of a stored tool output, fenced as untrusted data.
fn fetch(policy: &ContextPolicy, transcript: &[Message], args: &Value) -> String {
    let Some(id) = args["id"].as_str() else {
        return "Give the id from the cut-off note.".into();
    };
    let stored = transcript
        .iter()
        .flat_map(|m| &m.content)
        .find_map(|p| match p {
            ContentPart::ToolResult {
                call_id, content, ..
            } if call_id == id => Some(content),
            _ => None,
        });
    let Some(stored) = stored else {
        return format!("No stored output has the id \"{id}\".");
    };
    let limit = policy.output_limits.default.max_bytes.max(1);
    let max = args["max_bytes"]
        .as_u64()
        .map_or(limit, |n| (n as usize).clamp(1, limit));
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    fetch_slice(id, stored, offset, max).text
}

#[path = "context_shaping_specs.rs"]
mod specs;
use specs::{fetch_spec, more_spec};

#[cfg(test)]
#[path = "context_shaping_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "context_shaping_cmd_tests.rs"]
mod cmd_tests;
