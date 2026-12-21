//! Provider-neutral request/response model.
//!
//! Agents and the router speak only these types. Each provider adapter converts
//! to and from its wire format. Because a conversation is stored in this neutral
//! form, switching an in-flight task to a different provider is a re-encode,
//! not a restart.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    /// Results of tool calls, fed back to the model.
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text {
        text: String,
    },
    /// Base64 image data.
    Image {
        media_type: String,
        data: String,
    },
    ToolCall {
        id: String,
        name: String,
        arguments: serde_json::Value,
    },
    ToolResult {
        call_id: String,
        content: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentPart>,
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: vec![ContentPart::Text { text: text.into() }],
        }
    }
    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            content: vec![ContentPart::Text { text: text.into() }],
        }
    }
    pub fn tool_result(
        call_id: impl Into<String>,
        content: impl Into<String>,
        is_error: bool,
    ) -> Self {
        Self {
            role: Role::Tool,
            content: vec![ContentPart::ToolResult {
                call_id: call_id.into(),
                content: content.into(),
                is_error,
            }],
        }
    }

    /// Concatenated text parts.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|p| {
                if let ContentPart::Text { text } = p {
                    Some(text.as_str())
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("")
    }

    pub fn has_images(&self) -> bool {
        self.content
            .iter()
            .any(|p| matches!(p, ContentPart::Image { .. }))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema for the arguments object.
    pub input_schema: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    /// Provider model id. Filled in by the router when left empty.
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    #[serde(default)]
    pub tools: Vec<ToolSpec>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f32>,
    /// Request JSON output conforming to this schema, where supported.
    pub json_schema: Option<serde_json::Value>,
    /// Where to mark prompt-cache breakpoints, for providers that take
    /// explicit marks (Anthropic). Empty: no marks. Ignored elsewhere.
    #[serde(default)]
    pub cache_breakpoints: Vec<crate::cache::BreakpointAt>,
    /// How hard the model should think. `None`: nothing is sent and the
    /// provider's default applies. The gateway maps or drops a level the
    /// model does not have (see [`crate::effort`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<crate::effort::Effort>,
}

impl ChatRequest {
    pub fn needs_vision(&self) -> bool {
        self.messages.iter().any(Message::has_images)
    }
    pub fn needs_tools(&self) -> bool {
        !self.tools.is_empty()
    }
    /// Rough token estimate (chars / 4), used only for context-window fitting.
    /// Never reported as a measurement.
    pub fn estimate_tokens(&self) -> u32 {
        let mut chars = self.system.as_ref().map_or(0, String::len);
        for m in &self.messages {
            for p in &m.content {
                chars += match p {
                    ContentPart::Text { text } => text.len(),
                    ContentPart::Image { .. } => 4000, // conservative per-image allowance
                    ContentPart::ToolCall {
                        arguments, name, ..
                    } => name.len() + arguments.to_string().len(),
                    ContentPart::ToolResult { content, .. } => content.len(),
                };
            }
        }
        for t in &self.tools {
            chars += t.name.len() + t.description.len() + t.input_schema.to_string().len();
        }
        (chars / 4) as u32 + 16
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    EndTurn,
    MaxTokens,
    ToolUse,
    ContentFilter,
    Other,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Token counts as reported by the provider. `None` when not reported.
    /// `input_tokens` is the whole prompt, cached parts included (providers
    /// that report only the uncached remainder are summed up by the adapter).
    pub input_tokens: Option<u32>,
    pub output_tokens: Option<u32>,
    /// Part of `input_tokens` served from the provider's prompt cache.
    /// `None` when the provider did not report it (never "0 for unknown").
    #[serde(default)]
    pub cache_read_tokens: Option<u32>,
    /// Part of `input_tokens` written to the provider's prompt cache.
    #[serde(default)]
    pub cache_write_tokens: Option<u32>,
}

impl Usage {
    /// Usage from a provider that reports the uncached input separately from
    /// cache reads and writes (Anthropic, Bedrock Converse): `input_tokens`
    /// becomes the sum of the reported parts.
    pub fn from_split(
        uncached_input: Option<u32>,
        cache_read: Option<u32>,
        cache_write: Option<u32>,
        output: Option<u32>,
    ) -> Self {
        let input = uncached_input.map(|i| {
            i.saturating_add(cache_read.unwrap_or(0))
                .saturating_add(cache_write.unwrap_or(0))
        });
        Self {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_write_tokens: cache_write,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatResponse {
    pub model: String,
    pub message: Message,
    pub stop_reason: StopReason,
    pub usage: Usage,
}

impl ChatResponse {
    pub fn text(&self) -> String {
        self.message.text()
    }
    pub fn tool_calls(&self) -> impl Iterator<Item = (&str, &str, &serde_json::Value)> {
        self.message.content.iter().filter_map(|p| match p {
            ContentPart::ToolCall {
                id,
                name,
                arguments,
            } => Some((id.as_str(), name.as_str(), arguments)),
            _ => None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    TextDelta {
        text: String,
    },
    /// Final, fully assembled response (including any tool calls).
    Completed {
        response: ChatResponse,
    },
}

/// Three-valued capability flag. Providers often do not report capabilities;
/// we record "unknown" rather than pretending.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Yes,
    No,
    #[default]
    Unknown,
}

impl Support {
    pub fn from_bool(b: bool) -> Self {
        if b { Self::Yes } else { Self::No }
    }
    pub fn is_yes(self) -> bool {
        self == Self::Yes
    }
    /// For hard requirements, unknown is treated as "maybe": allowed, but ranked below a known yes.
    pub fn may(self) -> bool {
        self != Self::No
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub streaming: Support,
    pub tools: Support,
    pub vision: Support,
    pub structured_output: Support,
    pub embeddings: Support,
    pub audio_input: Support,
    pub reasoning: Support,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InfoSource {
    /// Reported by the provider's API.
    Provider,
    /// Set by the user.
    User,
    /// Runs on the user's hardware: no per-token charge (electricity is not tracked).
    Local,
    /// Not known.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pricing {
    /// USD per million input tokens.
    pub input_per_mtok: f64,
    /// USD per million output tokens.
    pub output_per_mtok: f64,
    pub source: InfoSource,
}

impl Pricing {
    pub fn cost(&self, usage: Usage) -> Option<f64> {
        let i = usage.input_tokens? as f64;
        let o = usage.output_tokens? as f64;
        Some((i * self.input_per_mtok + o * self.output_per_mtok) / 1_000_000.0)
    }
    pub fn is_free(&self) -> bool {
        self.input_per_mtok == 0.0 && self.output_per_mtok == 0.0
    }
}

/// What a provider told us about one model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub model_id: String,
    pub display_name: String,
    pub context_window: Option<u32>,
    pub max_output_tokens: Option<u32>,
    pub capabilities: Capabilities,
    pub pricing: Option<Pricing>,
    /// Size on disk for local models.
    pub size_bytes: Option<u64>,
    /// Free-form provider details (family, quantisation, parameter size...).
    #[serde(default)]
    pub details: serde_json::Value,
}

impl ModelInfo {
    pub fn basic(id: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            display_name: id.clone(),
            model_id: id,
            context_window: None,
            max_output_tokens: None,
            capabilities: Capabilities::default(),
            pricing: None,
            size_bytes: None,
            details: serde_json::Value::Null,
        }
    }
}

/// User-set corrections layered over provider-reported info.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelOverrides {
    pub display_name: Option<String>,
    pub context_window: Option<u32>,
    pub capabilities: Option<Capabilities>,
    pub pricing: Option<Pricing>,
    /// Excluded from routing.
    #[serde(default)]
    pub disabled: bool,
    /// Free-text strengths, e.g. ["coding", "rust"], used by the router as hints.
    #[serde(default)]
    pub strengths: Vec<String>,
    /// 1 (light) to 5 (frontier); user's judgement of reasoning strength.
    pub tier: Option<u8>,
}

impl ModelInfo {
    pub fn with_overrides(mut self, o: &ModelOverrides) -> Self {
        if let Some(n) = &o.display_name {
            self.display_name = n.clone();
        }
        if let Some(c) = o.context_window {
            self.context_window = Some(c);
        }
        if let Some(c) = o.capabilities {
            self.capabilities = c;
        }
        if let Some(p) = &o.pricing {
            self.pricing = Some(Pricing {
                source: InfoSource::User,
                ..p.clone()
            });
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_requires_both_token_counts() {
        let p = Pricing {
            input_per_mtok: 3.0,
            output_per_mtok: 15.0,
            source: InfoSource::User,
        };
        assert_eq!(
            p.cost(Usage {
                input_tokens: Some(1_000_000),
                output_tokens: Some(0),
                ..Default::default()
            }),
            Some(3.0)
        );
        assert_eq!(
            p.cost(Usage {
                input_tokens: Some(10),
                output_tokens: None,
                ..Default::default()
            }),
            None
        );
    }

    #[test]
    fn overrides_take_precedence() {
        let mut info = ModelInfo::basic("m");
        info.context_window = Some(8000);
        let o = ModelOverrides {
            context_window: Some(32000),
            ..Default::default()
        };
        assert_eq!(info.with_overrides(&o).context_window, Some(32000));
    }

    #[test]
    fn content_parts_serialize_with_type_tag() {
        let j = serde_json::to_value(ContentPart::Text { text: "hi".into() }).unwrap();
        assert_eq!(j, serde_json::json!({"type": "text", "text": "hi"}));
    }
}
