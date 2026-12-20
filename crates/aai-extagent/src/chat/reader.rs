//! Reads what Claude Code prints while it answers (`stream-json` with
//! partial messages) and decides when it has to be killed.

use super::{ChatEnd, ChatUsage};
use crate::launch::ExitKind;
use crate::parse::{
    AgentEvent, LimitNotice, UsageWindow, cut, latest_windows, limit_in_line, parse_output,
    str_field,
};
use crate::spec::OutputFormat;
use serde_json::Value;

const FORMAT: OutputFormat = OutputFormat::ClaudeStreamJson;

/// Message parts an answer without tools can consist of.
const PLAIN_BLOCKS: &[&str] = &["text", "thinking", "redacted_thinking"];

type Sink<'a> = &'a (dyn Fn(&str) + Send + Sync);

/// Why the run was killed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Trouble {
    /// It reported a tool, MCP server, plugin or hook, or did not say.
    NotLockedDown(String),
    Limit(LimitNotice),
}

#[derive(Default)]
pub(super) struct Reader {
    /// The first message was read and listed nothing.
    locked_down: bool,
    streamed: String,
    /// The final message: its text and whether it is an error.
    result: Option<(String, bool)>,
    /// Error category the program gave (`authentication_failed`, ...).
    category: Option<String>,
    pub usage: Option<ChatUsage>,
    pub windows: Vec<UsageWindow>,
    pub trouble: Option<Trouble>,
}

impl Reader {
    /// One complete line. `Some(reason)` kills the process tree.
    pub fn line(&mut self, line: &str, on_text: Sink<'_>) -> Option<String> {
        // Not JSON: a stray warning. It is not part of the answer.
        let v: Value = serde_json::from_str(line.trim()).ok()?;
        if let Some(limit) = limit_in_line(FORMAT, line) {
            self.keep_windows(line);
            let reason = limit.category.clone();
            self.trouble = Some(Trouble::Limit(limit));
            return Some(reason);
        }
        match str_field(&v, "type")? {
            "system" => self.system(&v),
            "stream_event" => self.stream(v.get("event")?, on_text),
            "assistant" => {
                if let Some(c) = str_field(&v, "error") {
                    self.category = Some(cut(c));
                }
                let blocks = v.pointer("/message/content")?.as_array()?;
                blocks.iter().find_map(|b| self.block(b))
            }
            "rate_limit_event" => {
                self.keep_windows(line);
                None
            }
            "result" => {
                self.result(&v);
                None
            }
            _ => None,
        }
    }

    fn refuse(&mut self, what: String) -> Option<String> {
        self.trouble = Some(Trouble::NotLockedDown(what.clone()));
        Some(what)
    }

    fn system(&mut self, v: &Value) -> Option<String> {
        match str_field(v, "subtype")? {
            "init" => {
                for list in ["tools", "mcp_servers", "plugins"] {
                    match v.get(list).and_then(Value::as_array) {
                        Some(found) if found.is_empty() => {}
                        Some(found) => {
                            let found = cut(&Value::from(found.clone()).to_string());
                            return self.refuse(format!("it started with {list}: {found}"));
                        }
                        None => return self.refuse(format!("it did not say which {list} it has")),
                    }
                }
                self.locked_down = true;
                None
            }
            s if s.starts_with("hook_") => {
                self.refuse("it ran a hook set by this computer's administrator".into())
            }
            _ => None,
        }
    }

    fn stream(&mut self, event: &Value, on_text: Sink<'_>) -> Option<String> {
        match str_field(event, "type")? {
            "content_block_start" => self.block(event.get("content_block")?),
            "content_block_delta" => {
                let delta = event.get("delta")?;
                if str_field(delta, "type") != Some("text_delta") {
                    return None;
                }
                if !self.locked_down {
                    return self.refuse("it answered before saying which tools it has".into());
                }
                let text = str_field(delta, "text")?;
                self.streamed.push_str(text);
                on_text(text);
                None
            }
            _ => None,
        }
    }

    fn block(&mut self, block: &Value) -> Option<String> {
        let kind = str_field(block, "type").unwrap_or("unknown");
        if PLAIN_BLOCKS.contains(&kind) {
            return None;
        }
        self.refuse(format!("it tried to do more than write: {}", cut(kind)))
    }

    fn result(&mut self, v: &Value) {
        let is_error = v.get("is_error").and_then(Value::as_bool).unwrap_or(false)
            || str_field(v, "subtype").is_some_and(|s| s.starts_with("error"));
        let text = str_field(v, "result").unwrap_or_default().to_string();
        self.result = Some((text, is_error));
        let n = |key: &str| v.get("usage")?.get(key)?.as_u64();
        let usage = ChatUsage {
            input_tokens: n("input_tokens"),
            output_tokens: n("output_tokens"),
            cache_read_tokens: n("cache_read_input_tokens"),
            cache_write_tokens: n("cache_creation_input_tokens"),
            reported_cost_usd: v.get("total_cost_usd").and_then(Value::as_f64),
        };
        if usage != ChatUsage::default() {
            self.usage = Some(usage);
        }
    }

    fn keep_windows(&mut self, line: &str) {
        let mut all = std::mem::take(&mut self.windows);
        for event in parse_output(FORMAT, line) {
            if let AgentEvent::UsageWindow(w) = event {
                all.push(w);
            }
        }
        self.windows = latest_windows(all.iter());
    }

    /// The answer, or the part that arrived.
    pub fn text(&self) -> String {
        match &self.result {
            Some((text, false)) if !text.is_empty() => text.clone(),
            _ => self.streamed.clone(),
        }
    }

    /// How it ended. `Err(reason)` when it failed without a known cause.
    pub fn end(&self, exit: &ExitKind, stderr: &str, name: &str) -> Result<ChatEnd, String> {
        let failed = |reason: String| Ok(ChatEnd::Failed { reason });
        match &self.trouble {
            Some(Trouble::NotLockedDown(what)) => {
                return failed(format!(
                    "{name} was stopped because it was not limited to writing: {what}"
                ));
            }
            Some(Trouble::Limit(l)) => {
                return match l.category.as_str() {
                    "rate_limit" => Ok(ChatEnd::LimitReached {
                        resets_at: l.resets_at.clone(),
                    }),
                    "authentication_failed" => Ok(ChatEnd::NotSignedIn),
                    _ => failed(l.describe(name)),
                };
            }
            None => {}
        }
        if *exit == ExitKind::TimedOut {
            return failed(format!("{name} took too long and was stopped"));
        }
        match &self.result {
            Some((_, false)) if !self.locked_down => failed(format!(
                "{name} did not say which tools it has, so its answer was not used"
            )),
            Some((_, false)) if self.text().trim().is_empty() => {
                Err(format!("{name} ended without an answer"))
            }
            Some((_, false)) => Ok(ChatEnd::Done),
            Some((said, true)) => match self.category.as_deref() {
                Some("authentication_failed") => Ok(ChatEnd::NotSignedIn),
                Some("rate_limit") => Ok(ChatEnd::LimitReached { resets_at: None }),
                _ => Err(match first_line(said) {
                    Some(l) => format!("{name} said: {l}"),
                    None => format!("{name} reported an error"),
                }),
            },
            None if stderr.to_ascii_lowercase().contains("unknown option") => failed(format!(
                "this version of {name} is too old for chat; update it"
            )),
            None => Err(match first_line(stderr) {
                Some(l) => format!("{name} stopped: {l}"),
                None => format!("{name} ended without an answer"),
            }),
        }
    }
}

fn first_line(s: &str) -> Option<String> {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(line.chars().take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INIT: &str =
        r#"{"type":"system","subtype":"init","tools":[],"mcp_servers":[],"plugins":[]}"#;
    const DELTA: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hej"}}}"#;

    /// Feeds lines until one asks for the kill; says whether one did.
    fn read(lines: &[&str]) -> (Reader, bool) {
        let mut r = Reader::default();
        let killed = lines.iter().any(|l| r.line(l, &|_| {}).is_some());
        (r, killed)
    }

    fn ended(r: &Reader) -> Result<ChatEnd, String> {
        r.end(&ExitKind::Exited(Some(1)), "", "Claude Code")
    }

    #[test]
    fn anything_loaded_or_unknown_kills_the_run() {
        for line in [
            r#"{"type":"system","subtype":"init","tools":["Bash"],"mcp_servers":[],"plugins":[]}"#,
            r#"{"type":"system","subtype":"init","tools":[],"mcp_servers":[{"name":"x"}],"plugins":[]}"#,
            r#"{"type":"system","subtype":"init","tools":[],"mcp_servers":[],"plugins":[{"name":"p"}]}"#,
            r#"{"type":"system","subtype":"init","mcp_servers":[],"plugins":[]}"#,
            r#"{"type":"system","subtype":"hook_started","hook_name":"SessionStart"}"#,
            DELTA,
        ] {
            let (r, killed) = read(&[line]);
            assert!(killed, "{line}");
            assert!(matches!(ended(&r), Ok(ChatEnd::Failed { .. })), "{line}");
        }
        assert!(!read(&[INIT, DELTA]).1);
    }

    #[test]
    fn a_tool_call_kills_the_run_wherever_it_shows() {
        for call in [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read"}]}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"server_tool_use"}}}"#,
        ] {
            assert!(read(&[INIT, call]).1, "{call}");
        }
    }

    #[test]
    fn a_result_without_the_first_message_is_not_an_answer() {
        let (r, _) = read(&[r#"{"type":"result","is_error":false,"result":"hi"}"#]);
        assert!(matches!(ended(&r), Ok(ChatEnd::Failed { .. })));
    }

    #[test]
    fn an_error_marked_success_is_still_an_error() {
        let (r, _) = read(&[
            INIT,
            r#"{"type":"assistant","error":"rate_limit","message":{"content":[{"type":"text","text":"limit"}]}}"#,
            r#"{"type":"result","subtype":"success","is_error":true,"result":"limit"}"#,
        ]);
        assert_eq!(ended(&r), Ok(ChatEnd::LimitReached { resets_at: None }));
        assert_eq!(r.text(), "", "the error text is not shown as the answer");
    }

    #[test]
    fn an_old_version_is_named_as_such() {
        let end = Reader::default().end(
            &ExitKind::Exited(Some(1)),
            "error: unknown option '--restricted'",
            "Claude Code",
        );
        assert!(matches!(end, Ok(ChatEnd::Failed { reason }) if reason.contains("too old")));
    }
}
