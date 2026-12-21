//! The four checks. Each sends ordinary chat requests and judges the answer
//! in plain code; nothing the model says is executed or trusted beyond that.

use super::{CheckOutcome, ContextCheck, SpeedCheck, context_steps, request_error};
use aai_gateway::{ChatRequest, ChatResponse, ContentPart, Message, ModelProvider, Role, ToolSpec};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const TOOL_NAME: &str = "lookup_code";
const TEST_PROMPT: &str = "You are being tested. Follow the instructions exactly.";
/// Characters per token assumed when building filler (the usual ~4 for
/// English text); the server's own prompt count is used when it reports one.
const CHARS_PER_TOKEN: usize = 4;

pub(super) struct Checker<'a> {
    pub provider: &'a dyn ModelProvider,
    pub model: &'a str,
    pub timeout: Duration,
}

/// A code the model cannot guess: digits from the clock, salted per use.
fn code(salt: u32) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let mut x = u64::from(nanos) ^ (u64::from(salt) << 32) ^ 0x9E37_79B9_7F4A_7C15;
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    format!("{:06}", x % 1_000_000)
}

fn snippet(s: &str) -> String {
    let t: String = s.chars().take(120).collect();
    if t.len() < s.len() {
        format!("{t}…")
    } else {
        t
    }
}

/// One request for one call of a harmless made-up tool, and the judgement of
/// the answer. No real tool runs. Used by the lab's probe and by the one
/// check a person asks for before hiring.
pub struct ToolQuestion {
    word: String,
}

impl Default for ToolQuestion {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolQuestion {
    pub fn new() -> Self {
        Self {
            word: format!("w{}", code(1)),
        }
    }

    pub fn request(&self, model: &str, max_tokens: u32) -> ChatRequest {
        ChatRequest {
            model: model.to_string(),
            system: Some(TEST_PROMPT.into()),
            messages: vec![Message::user(format!(
                "Call the {TOOL_NAME} tool with the argument name set to \"{}\". Do not answer in text.",
                self.word
            ))],
            max_tokens: Some(max_tokens),
            tools: vec![ToolSpec {
                name: TOOL_NAME.into(),
                description: "Look up the code stored under a name.".into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {"name": {"type": "string"}},
                    "required": ["name"]
                }),
            }],
            ..Default::default()
        }
    }

    /// Passed only when the first call is this tool with the asked argument.
    pub fn judge(&self, answer: &ChatResponse) -> CheckOutcome {
        let Some((_, name, args)) = answer.tool_calls().next() else {
            return CheckOutcome::failed(format!(
                "answered in text instead of calling the tool: \"{}\"",
                snippet(&answer.text())
            ));
        };
        if name != TOOL_NAME {
            return CheckOutcome::failed(format!("called an unknown tool \"{}\"", snippet(name)));
        }
        let got = args.get("name").and_then(Value::as_str).map(str::trim);
        if got != Some(self.word.as_str()) {
            return CheckOutcome::failed(format!(
                "called the tool with the wrong arguments: {}",
                snippet(&args.to_string())
            ));
        }
        CheckOutcome::passed("called the tool correctly")
    }
}

impl Checker<'_> {
    fn request(&self, user: String) -> ChatRequest {
        ChatRequest {
            model: self.model.to_string(),
            system: Some(TEST_PROMPT.into()),
            messages: vec![Message::user(user)],
            temperature: Some(0.0),
            max_tokens: Some(200),
            ..Default::default()
        }
    }

    async fn send(&self, req: &ChatRequest) -> Result<ChatResponse, CheckOutcome> {
        match tokio::time::timeout(self.timeout, self.provider.chat(req)).await {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(e)) => Err(request_error(&e)),
            Err(_) => Err(CheckOutcome::error(format!(
                "no answer within {} s",
                self.timeout.as_secs()
            ))),
        }
    }

    /// Ask for one call of a fake tool with a given argument, hand back a
    /// result, and expect the model to use that result in its answer.
    pub async fn tools(&self) -> CheckOutcome {
        let question = ToolQuestion::new();
        let word = &question.word;
        let secret = code(2);
        let mut req = question.request(self.model, 200);
        req.temperature = Some(0.0);
        let first = match self.send(&req).await {
            Ok(r) => r,
            Err(e) => return e,
        };
        let judged = question.judge(&first);
        let Some((id, name, args)) = first
            .tool_calls()
            .next()
            .filter(|_| judged.verdict == super::Verdict::Passed)
        else {
            return judged;
        };
        let call = ContentPart::ToolCall {
            id: id.to_string(),
            name: name.to_string(),
            arguments: args.clone(),
        };
        req.messages.push(Message {
            role: Role::Assistant,
            content: vec![call],
        });
        req.messages.push(Message::tool_result(
            id,
            format!("The code stored under {word} is {secret}. Tell the user this code."),
            false,
        ));
        let second = match self.send(&req).await {
            Ok(r) => r,
            Err(e) => return e,
        };
        if second.text().contains(&secret) {
            CheckOutcome::passed("called the tool correctly and used its result")
        } else if second.tool_calls().next().is_some() {
            CheckOutcome::failed("called the tool again instead of using its result")
        } else {
            CheckOutcome::failed(format!(
                "called the tool, but did not use its result: \"{}\"",
                snippet(&second.text())
            ))
        }
    }

    /// Ask for a small JSON object conforming to a schema.
    pub async fn structured_output(&self) -> CheckOutcome {
        let mut req = self.request(
            "Describe three fruits as JSON: set \"count\" to 3 and \"items\" to a list of their names."
                .into(),
        );
        req.json_schema = Some(json!({
            "type": "object",
            "properties": {
                "count": {"type": "integer"},
                "items": {"type": "array", "items": {"type": "string"}}
            },
            "required": ["count", "items"]
        }));
        let r = match self.send(&req).await {
            Ok(r) => r,
            Err(e) => return e,
        };
        judge_json(&r.text())
    }

    /// One short generation, timed end to end.
    pub async fn speed(&self) -> SpeedCheck {
        let mut req = self.request("Write the numbers from 1 to 100, separated by spaces.".into());
        req.max_tokens = Some(256);
        let started = Instant::now();
        let result = self.send(&req).await;
        let elapsed = started.elapsed();
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        let r = match result {
            Ok(r) => r,
            Err(outcome) => {
                return SpeedCheck {
                    outcome,
                    tokens_per_sec: None,
                    output_tokens: None,
                    elapsed_ms,
                };
            }
        };
        let tokens = r.usage.output_tokens;
        let secs = elapsed.as_secs_f64();
        let (outcome, tps) = match tokens {
            Some(n) if n > 0 && secs > 0.0 => {
                let tps = f64::from(n) / secs;
                (
                    CheckOutcome::passed(format!("{n} tokens in {secs:.1} s")),
                    Some(tps),
                )
            }
            Some(_) => (CheckOutcome::failed("the model produced no output"), None),
            None => (
                CheckOutcome::error("the server reported no token counts, so speed is unknown"),
                None,
            ),
        };
        SpeedCheck {
            outcome,
            tokens_per_sec: tps,
            output_tokens: tokens,
            elapsed_ms,
        }
    }

    /// Recall a code from the start of ever larger prompts.
    pub async fn context(&self, bound: u32) -> ContextCheck {
        let mut passed = None;
        for (i, step) in context_steps(bound).into_iter().enumerate() {
            let secret = code(100 + i as u32);
            let mut req = self.request(needle_prompt(&secret, step));
            req.max_tokens = Some(32);
            let r = match self.send(&req).await {
                Ok(r) => r,
                Err(outcome) => {
                    return ContextCheck {
                        outcome,
                        bound,
                        passed_tokens: passed,
                        failed_at: None,
                    };
                }
            };
            let measured = r.usage.input_tokens.filter(|&n| n > 0).unwrap_or(step);
            if !r.text().contains(&secret) {
                let what = match passed {
                    Some(p) => format!("recalled the code at {p} tokens, but not at {step}"),
                    None => format!("did not recall the code at {step} tokens"),
                };
                return ContextCheck {
                    outcome: CheckOutcome::failed(what),
                    bound,
                    passed_tokens: passed,
                    failed_at: Some(step),
                };
            }
            passed = Some(measured);
        }
        ContextCheck {
            outcome: CheckOutcome::passed(format!(
                "recalled the code up to the bound of {bound} tokens"
            )),
            bound,
            passed_tokens: passed,
            failed_at: None,
        }
    }
}

/// A prompt of about `tokens` tokens: the code first, filler, the question last.
pub(super) fn needle_prompt(secret: &str, tokens: u32) -> String {
    let head = format!("Remember this code: {secret}. You will be asked for it at the end.\n");
    let tail = "\nWhat was the code given at the very start? Reply with the code only.";
    let target = (tokens as usize * CHARS_PER_TOKEN * 9) / 10;
    let mut s = String::with_capacity(target + 200);
    s.push_str(&head);
    let mut n = 1u32;
    while s.len() + tail.len() < target {
        s.push_str(&format!(
            "Line {n}: the harbour was quiet and the boats rocked gently.\n"
        ));
        n += 1;
    }
    s.push_str(tail);
    s
}

/// Valid JSON for the schema: an object with `count` 3 and three names.
/// A reply wrapped in a code fence is accepted but said so.
pub(super) fn judge_json(text: &str) -> CheckOutcome {
    let t = text.trim();
    let (body, fenced) = match t.strip_prefix("```") {
        Some(rest) => {
            let rest = rest.strip_prefix("json").unwrap_or(rest);
            (rest.trim_end_matches('`').trim(), true)
        }
        None => (t, false),
    };
    let v: Value = match serde_json::from_str(body) {
        Ok(v) => v,
        Err(_) => {
            return CheckOutcome::failed(format!(
                "the reply is not valid JSON: \"{}\"",
                snippet(t)
            ));
        }
    };
    let count_ok = v.get("count").and_then(Value::as_i64) == Some(3);
    let items_ok = v
        .get("items")
        .and_then(Value::as_array)
        .is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_string));
    if count_ok && items_ok {
        CheckOutcome::passed(if fenced {
            "valid JSON for the schema (wrapped in a code fence)"
        } else {
            "valid JSON for the schema"
        })
    } else {
        CheckOutcome::failed(format!(
            "valid JSON, but not the requested shape: {}",
            snippet(&v.to_string())
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::Verdict;

    #[test]
    fn json_is_judged_by_shape() {
        assert_eq!(
            judge_json(r#"{"count":3,"items":["a","b","c"]}"#).verdict,
            Verdict::Passed
        );
        let fenced = judge_json("```json\n{\"count\":3,\"items\":[\"a\",\"b\",\"c\"]}\n```");
        assert_eq!(fenced.verdict, Verdict::Passed);
        assert!(fenced.detail.contains("code fence"));
        assert_eq!(judge_json("Sure! Here you go").verdict, Verdict::Failed);
        assert_eq!(
            judge_json(r#"{"count":"3","items":["a"]}"#).verdict,
            Verdict::Failed
        );
    }

    #[test]
    fn needle_prompt_has_the_code_first_and_about_the_right_size() {
        let p = needle_prompt("123456", 2048);
        assert!(p.starts_with("Remember this code: 123456."));
        assert!(p.ends_with("Reply with the code only."));
        let approx = p.len() / CHARS_PER_TOKEN;
        assert!((1700..=2048).contains(&approx), "{approx}");
    }

    #[test]
    fn codes_differ_by_salt() {
        assert_ne!(code(1), code(2));
        assert_eq!(code(3).len(), 6);
    }
}
