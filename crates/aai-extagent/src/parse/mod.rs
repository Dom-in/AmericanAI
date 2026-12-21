//! CLI output into neutral events.
//!
//! All of it is untrusted: a vendor CLI relays model text, file contents and
//! tool results it saw in the repository. Nothing here is ever executed, and
//! [`fence_for_model`] is the only way the text should reach another model.

mod acp;
mod claude;
mod gemini;
mod generic;
mod windows;

pub(crate) use claude::writes_files;
pub use windows::{UsageWindow, latest_windows};

use crate::spec::OutputFormat;
use serde::{Deserialize, Serialize};

/// Longest string kept in one event; longer ones are cut with a marker.
pub const MAX_EVENT_TEXT: usize = 16 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    /// Prompt-cache reads and writes, when the CLI reports them separately.
    #[serde(default)]
    pub cache_read_tokens: Option<u64>,
    #[serde(default)]
    pub cache_write_tokens: Option<u64>,
    /// The one model the CLI says it used. `None` when it named none, or
    /// named several (then no single price applies).
    #[serde(default)]
    pub model: Option<String>,
    /// These figures already include every earlier usage event of the run.
    #[serde(default)]
    pub running_total: bool,
    /// `cost_usd` is Claude Code's running total for the whole run.
    #[serde(default)]
    pub cost_running_total: bool,
    /// The same tokens per model, when the CLI reported them that way.
    #[serde(default)]
    pub models: Vec<ModelTokens>,
    /// The CLI said it knew no price for a model it used: no figure for the
    /// run is complete from here on, not even an earlier one.
    #[serde(default)]
    pub cost_unknown: bool,
}

/// Tokens one model used in a run, as the CLI reported them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelTokens {
    pub model: String,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
}

/// Most models kept for one run.
pub(crate) const MAX_MODELS: usize = 50;

/// Longest model name kept, in characters.
pub const MAX_MODEL_NAME: usize = 200;

/// Highest cost figure believed for one run, in USD. Anything above it is a
/// broken number (a value like 1e308 would add up to Infinity), not a cost.
pub const MAX_RUN_ESTIMATE_USD: f64 = 100_000.0;

/// `usd` when it is a believable cost for one run; otherwise nothing, logged.
pub fn sane_estimate(usd: f64) -> Option<f64> {
    if usd.is_finite() && (0.0..=MAX_RUN_ESTIMATE_USD).contains(&usd) {
        return Some(usd);
    }
    tracing::warn!(
        usd,
        "dropped a CLI cost figure outside 0..={MAX_RUN_ESTIMATE_USD} USD"
    );
    None
}

/// A model name cut to [`MAX_MODEL_NAME`] characters.
pub(crate) fn model_name(name: &str) -> String {
    name.chars().take(MAX_MODEL_NAME).collect()
}

/// One row per model name: names that are the same (after cutting) are
/// added together instead of stored twice.
pub fn merge_models(models: Vec<ModelTokens>) -> Vec<ModelTokens> {
    let mut out: Vec<ModelTokens> = Vec::with_capacity(models.len());
    for mut m in models {
        m.model = model_name(&m.model);
        match out.iter_mut().find(|o| o.model == m.model) {
            Some(o) => {
                add(&mut o.input_tokens, m.input_tokens);
                add(&mut o.output_tokens, m.output_tokens);
                add(&mut o.cache_read_tokens, m.cache_read_tokens);
                add(&mut o.cache_write_tokens, m.cache_write_tokens);
            }
            None => out.push(m),
        }
    }
    out
}

impl Usage {
    fn is_zero(&self) -> bool {
        [
            self.input_tokens,
            self.output_tokens,
            self.cache_read_tokens,
            self.cache_write_tokens,
        ]
        .iter()
        .all(|n| n.unwrap_or(0) == 0)
    }
}

/// The CLI hit a usage limit, a billing problem or lost its login. The run
/// is stopped and handed over with the reset time; never retried, and the
/// account is never switched to get around it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitNotice {
    /// Vendor category (`rate_limit`, `billing_error`, `authentication_failed`).
    pub category: String,
    /// When the limit resets, as the vendor reported it.
    pub resets_at: Option<String>,
}

impl LimitNotice {
    /// Owner-facing text ("subscription limit reached until ...").
    pub fn describe(&self, agent: &str) -> String {
        match (self.category.as_str(), &self.resets_at) {
            ("rate_limit", Some(t)) => format!("{agent} subscription limit reached until {t}"),
            ("authentication_failed", _) => {
                format!("{agent} is no longer signed in; open the login window")
            }
            ("billing_error", _) => format!("{agent} reported a billing problem"),
            (c, Some(t)) => format!("{agent} stopped on {c} until {t}"),
            (c, None) => format!("{agent} stopped on {c}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentEvent {
    AssistantText {
        text: String,
    },
    /// The CLI reports that its own internal tool ran. Informational only:
    /// these tools run outside AmericanAI's gatekeeper.
    ToolCall {
        name: String,
        detail: String,
    },
    /// The CLI reports a file write. The authoritative list is the git
    /// change set taken after the run.
    FileChanged {
        path: String,
    },
    /// The CLI refused a call of its own tool, because nobody allowed it.
    /// `target` is the file it was about, when the CLI names it.
    Denied {
        call: String,
        name: String,
        target: Option<String>,
    },
    FinalResult {
        text: String,
        is_error: bool,
    },
    Usage(Usage),
    /// A usage window as the CLI reported it (see [`UsageWindow`]).
    UsageWindow(UsageWindow),
    Limit(LimitNotice),
    /// A line that did not match the format (kept, cut, never interpreted).
    Unparsed {
        line: String,
    },
}

/// Parse a whole captured stdout.
pub fn parse_output(format: OutputFormat, stdout: &str) -> Vec<AgentEvent> {
    match format {
        OutputFormat::PlainText => {
            let text = stdout.trim();
            if text.is_empty() {
                Vec::new()
            } else {
                vec![AgentEvent::FinalResult {
                    text: cut(text),
                    is_error: false,
                }]
            }
        }
        OutputFormat::JsonLines => each_line(stdout, generic::parse_line),
        OutputFormat::ClaudeStreamJson => each_line(stdout, claude::parse_line),
        OutputFormat::GeminiStreamJson => {
            let mut events = each_line(stdout, gemini::parse_line);
            gemini::synthesise_final(&mut events);
            events
        }
        OutputFormat::AgentClientProtocol => acp::parse(stdout),
    }
}

/// Check one stdout line while the CLI runs: a limit stops the run.
pub fn limit_in_line(format: OutputFormat, line: &str) -> Option<LimitNotice> {
    if format != OutputFormat::ClaudeStreamJson {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    match str_field(&value, "type") {
        Some("system") => claude::limit_in(&value),
        Some("rate_limit_event") => claude::rejected_limit(&value),
        _ => None,
    }
}

/// The last reported state of each usage window among the events.
pub fn usage_windows(events: &[AgentEvent]) -> Vec<UsageWindow> {
    latest_windows(events.iter().filter_map(|e| match e {
        AgentEvent::UsageWindow(w) => Some(w),
        _ => None,
    }))
}

/// The first limit among the events.
pub fn first_limit(events: &[AgentEvent]) -> Option<LimitNotice> {
    events.iter().find_map(|e| match e {
        AgentEvent::Limit(n) => Some(n.clone()),
        _ => None,
    })
}

fn each_line(stdout: &str, parse: fn(&serde_json::Value) -> Vec<AgentEvent>) -> Vec<AgentEvent> {
    let mut events = Vec::new();
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<serde_json::Value>(line) {
            Ok(value) => events.extend(parse(&value)),
            Err(_) => events.push(AgentEvent::Unparsed { line: cut(line) }),
        }
    }
    events
}

/// The last final result, else all assistant text joined.
pub fn final_text(events: &[AgentEvent]) -> Option<(String, bool)> {
    let last = events.iter().rev().find_map(|e| match e {
        AgentEvent::FinalResult { text, is_error } => Some((text.clone(), *is_error)),
        _ => None,
    });
    last.or_else(|| {
        let joined: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::AssistantText { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        (!joined.is_empty()).then(|| (cut(&joined.join("\n")), false))
    })
}

/// Usage over every usage event: added up, except that a running total
/// replaces what came before it (unless it is zeroed, as after a crash).
pub fn total_usage(events: &[AgentEvent]) -> Option<Usage> {
    let mut total: Option<Usage> = None;
    for e in events {
        if let AgentEvent::Usage(u) = e {
            if u.running_total {
                if total.is_none() || !u.is_zero() {
                    let before = total.take().and_then(|t| t.cost_usd);
                    let mut now = u.clone();
                    if !u.cost_unknown {
                        now.cost_usd = now.cost_usd.or(before);
                    }
                    total = Some(now);
                }
                continue;
            }
            let t = total.get_or_insert_with(Usage::default);
            add(&mut t.input_tokens, u.input_tokens);
            add(&mut t.output_tokens, u.output_tokens);
            add(&mut t.cache_read_tokens, u.cache_read_tokens);
            add(&mut t.cache_write_tokens, u.cache_write_tokens);
            if u.model.is_some() {
                t.model = u.model.clone();
            }
            if u.cost_unknown {
                t.cost_usd = None;
                t.cost_unknown = true;
            } else if let Some(c) = u.cost_usd {
                if u.cost_running_total {
                    t.cost_usd = Some(c);
                    t.cost_unknown = false;
                } else if !t.cost_unknown {
                    t.cost_usd = Some(t.cost_usd.unwrap_or(0.0) + c);
                }
            }
        }
    }
    if let Some(t) = total.as_mut() {
        t.cost_usd = t.cost_usd.and_then(sane_estimate);
    }
    total
}

fn add(slot: &mut Option<u64>, v: Option<u64>) {
    if let Some(v) = v {
        *slot = Some(slot.unwrap_or(0).saturating_add(v));
    }
}

/// `text` as data for a model, inside the standard untrusted-content fence.
pub fn fence_for_model(agent_id: &str, text: &str) -> String {
    aai_tools::fence_untrusted(&format!("external_agent.{agent_id}"), text)
}

/// At most [`MAX_EVENT_TEXT`] bytes, cut on a character boundary.
pub(crate) fn cut(s: &str) -> String {
    if s.len() <= MAX_EVENT_TEXT {
        return s.to_string();
    }
    let mut end = MAX_EVENT_TEXT;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[... cut: {} more bytes ...]", &s[..end], s.len() - end)
}

pub(crate) fn str_field<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(serde_json::Value::as_str)
}

/// A short, single-line description of a tool's input for display.
pub(crate) fn brief(v: Option<&serde_json::Value>) -> String {
    let Some(v) = v else { return String::new() };
    let s = v.to_string();
    let mut end = s.len().min(300);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}
