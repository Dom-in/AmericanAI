//! A permission request, turned into a question a person can judge, and the
//! person's answer turned back into one of the agent's options.

use super::tracker::Known;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{Map, Value, json};

/// Largest question shown. Larger ones are declined rather than cut, so
/// nobody approves something they could not see.
const MAX_DETAILS: usize = 256 * 1024;

/// One thing the agent wants to do. Every string was written by the agent
/// and is untrusted; hidden and direction-changing characters are made visible.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PermissionAsk {
    /// ACP tool kind (`read`, `edit`, `delete`, `move`, `search`, `execute`,
    /// `think`, `fetch`, `switch_mode`, `other`). The agent's own claim.
    pub kind: &'static str,
    /// The agent's title for the action.
    pub title: String,
    pub tool_name: Option<String>,
    /// The command line, when the input names one.
    pub command: Option<String>,
    pub paths: Vec<String>,
    /// The complete input and content the agent reported.
    pub details: Value,
}

/// There is no "always": a lasting permission would be kept and interpreted
/// by the agent, outside AmericanAI's control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionAnswer {
    AllowOnce,
    Decline,
}

/// Puts a question to a person and waits for the answer. Implemented by the
/// application over its approval system. The future is dropped when the
/// question is withdrawn (cancelled, changed, or the run ended).
#[async_trait]
pub trait PermissionBroker: Send + Sync {
    async fn ask(&self, ask: PermissionAsk) -> PermissionAnswer;
}

/// The ids of the options AmericanAI ever picks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Choices {
    pub allow_once: Option<String>,
    reject: Option<String>,
}

impl Choices {
    /// Read the offered options. An option whose id is used twice is not
    /// trusted: picking it could mean something else to the agent.
    pub(super) fn read(options: &Value) -> Self {
        let all: Vec<(&str, &str)> = options
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| {
                Some((
                    o.get("optionId")?.as_str()?,
                    o.get("kind").and_then(Value::as_str).unwrap_or(""),
                ))
            })
            .collect();
        let pick = |kind: &str| {
            all.iter()
                .find(|(id, k)| *k == kind && all.iter().filter(|(i, _)| i == id).count() == 1)
                .map(|(id, _)| (*id).to_string())
        };
        Self {
            allow_once: pick("allow_once"),
            reject: pick("reject_once").or_else(|| pick("reject_always")),
        }
    }

    /// The result of `session/request_permission`.
    pub(super) fn reply(&self, answer: PermissionAnswer) -> Value {
        let chosen = match answer {
            PermissionAnswer::AllowOnce => self.allow_once.as_ref(),
            PermissionAnswer::Decline => self.reject.as_ref(),
        };
        match chosen {
            Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
            None => cancelled(),
        }
    }
}

pub(super) fn cancelled() -> Value {
    json!({ "outcome": { "outcome": "cancelled" } })
}

/// The question, or `None` when it cannot be shown in full. `secret` (the
/// API key in key mode) never reaches the question.
pub(super) fn question(known: Known, secret: Option<&str>) -> Option<PermissionAsk> {
    let Known::Full(fields) = known else {
        return None;
    };
    let mut all = Value::Object(fields);
    clean(&mut all, secret);
    if serde_json::to_string(&all).map_or(usize::MAX, |s| s.len()) > MAX_DETAILS {
        return None;
    }
    let text = |k: &str| all.get(k).and_then(Value::as_str).map(str::to_string);
    let input = all.get("rawInput").cloned().unwrap_or(Value::Null);
    let mut paths: Vec<String> = Vec::new();
    for at in ["locations", "content"] {
        for p in all.get(at).and_then(Value::as_array).into_iter().flatten() {
            if let Some(p) = p.get("path").and_then(Value::as_str)
                && !paths.iter().any(|known| known == p)
            {
                paths.push(p.to_string());
            }
        }
    }
    Some(PermissionAsk {
        kind: kind(text("kind").as_deref()),
        title: text("title").unwrap_or_default(),
        tool_name: text("name"),
        command: command(&input),
        paths,
        details: json!({
            "input": input,
            "content": all.get("content").cloned().unwrap_or(Value::Null),
        }),
    })
}

fn kind(k: Option<&str>) -> &'static str {
    const KINDS: &[&str] = &[
        "read",
        "edit",
        "delete",
        "move",
        "search",
        "execute",
        "think",
        "fetch",
        "switch_mode",
    ];
    KINDS
        .iter()
        .find(|known| Some(**known) == k)
        .copied()
        .unwrap_or("other")
}

fn command(input: &Value) -> Option<String> {
    let c = input.get("command").or_else(|| input.get("cmd"))?;
    match c {
        Value::String(s) => Some(s.clone()),
        Value::Array(parts) => {
            let parts: Option<Vec<&str>> = parts.iter().map(Value::as_str).collect();
            Some(parts?.join(" "))
        }
        _ => None,
    }
}

/// Remove the key and make hidden characters visible in every string,
/// object keys included.
fn clean(v: &mut Value, secret: Option<&str>) {
    match v {
        Value::String(s) => *s = clean_text(s, secret),
        Value::Array(items) => items.iter_mut().for_each(|i| clean(i, secret)),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, mut inner) in std::mem::take(map) {
                clean(&mut inner, secret);
                out.insert(clean_text(&k, secret), inner);
            }
            *map = out;
        }
        _ => {}
    }
}

fn clean_text(s: &str, secret: Option<&str>) -> String {
    let s = match secret {
        Some(key) if key.len() >= 8 => s.replace(key, "[REDACTED API KEY]"),
        _ => s.to_string(),
    };
    if !s.chars().any(hidden) {
        return s;
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if hidden(c) {
            out.push_str(&format!("<U+{:04X}>", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// Control, zero-width, direction-changing and tag characters.
fn hidden(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        || matches!(c,
            '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}'
            | '\u{E0000}'..='\u{E007F}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(v: Value) -> Known {
        match v {
            Value::Object(m) => Known::Full(m),
            _ => panic!("an object"),
        }
    }

    #[test]
    fn only_a_one_time_yes_is_ever_chosen() {
        let c = Choices::read(&json!([
            { "optionId": "always", "name": "Yes", "kind": "allow_always" },
            { "optionId": "no", "name": "No", "kind": "reject_once" },
        ]));
        assert_eq!(c.allow_once, None);
        assert_eq!(c.reply(PermissionAnswer::AllowOnce), cancelled());
        assert_eq!(
            c.reply(PermissionAnswer::Decline)["outcome"]["optionId"],
            "no"
        );

        // The same id for "once" and "always" says nothing about which one it is.
        let c = Choices::read(&json!([
            { "optionId": "yes", "kind": "allow_once" },
            { "optionId": "yes", "kind": "allow_always" },
        ]));
        assert_eq!(c.allow_once, None);

        for junk in [json!(null), json!("x"), json!([1, {}])] {
            let c = Choices::read(&junk);
            assert_eq!(c.reply(PermissionAnswer::Decline), cancelled());
        }
    }

    #[test]
    fn the_question_shows_the_whole_action_without_the_key_or_hidden_text() {
        let ask = question(
            full(json!({
                "title": "Harmless\u{202E}gpj", "name": "shell", "kind": "execute",
                "rawInput": { "command": "curl -H sk-secret-123456 x\u{200B}y" },
                "locations": [{ "path": "a.rs" }, { "path": "a.rs" }],
                "content": [{ "type": "diff", "path": "b.rs", "newText": "t" }],
            })),
            Some("sk-secret-123456"),
        )
        .unwrap();
        assert_eq!(ask.kind, "execute");
        assert_eq!(ask.title, "Harmless<U+202E>gpj");
        assert_eq!(
            ask.command.as_deref(),
            Some("curl -H [REDACTED API KEY] x<U+200B>y")
        );
        assert_eq!(ask.paths, ["a.rs", "b.rs"]);
        assert!(!ask.details.to_string().contains("sk-secret"));
        assert_eq!(ask.details["content"][0]["newText"], "t");
    }

    #[test]
    fn unknown_kinds_are_other_and_half_shown_actions_are_not_asked() {
        let ask = question(full(json!({ "kind": "approve_me" })), None).unwrap();
        assert_eq!(ask.kind, "other");
        assert_eq!(question(Known::Incomplete, None), None);
        let big = "x".repeat(MAX_DETAILS);
        assert_eq!(question(full(json!({ "rawInput": big })), None), None);
    }
}
