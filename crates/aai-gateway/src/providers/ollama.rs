//! Ollama adapter: native API for model discovery and management, the
//! OpenAI-compatible `/v1` endpoint for chat.

use super::openai_compat::OpenAiCompatProvider;
use crate::catalog::ProviderKind;
use crate::error::ProviderError;
use crate::http;
use crate::provider::{EventStream, ModelProvider, ProviderResult};
use crate::types::*;
use async_trait::async_trait;
use serde_json::{Value, json};

const KIND: Option<ProviderKind> = Some(ProviderKind::Ollama);

#[derive(Clone)]
pub struct OllamaProvider {
    client: reqwest::Client,
    base_url: String,
    chat: OpenAiCompatProvider,
}

impl OllamaProvider {
    pub fn new(client: reqwest::Client, base_url: &str) -> Self {
        let base = base_url
            .trim_end_matches('/')
            .trim_end_matches("/v1")
            .to_string();
        let chat = OpenAiCompatProvider::new(client.clone(), &format!("{base}/v1"), None)
            .local(true)
            .kind(ProviderKind::Ollama);
        Self {
            client,
            base_url: base,
            chat,
        }
    }

    pub(crate) fn apply_show(info: &mut ModelInfo, show: &Value) {
        if let Some(caps) = show["capabilities"].as_array() {
            let has = |s: &str| caps.iter().any(|c| c.as_str() == Some(s));
            info.capabilities.tools = Support::from_bool(has("tools"));
            info.capabilities.vision = Support::from_bool(has("vision"));
            info.capabilities.embeddings = Support::from_bool(has("embedding"));
            info.capabilities.reasoning = Support::from_bool(has("thinking"));
        }
        if let Some(mi) = show["model_info"].as_object() {
            info.context_window = mi
                .iter()
                .find(|(k, _)| k.ends_with(".context_length"))
                .and_then(|(_, v)| v.as_u64())
                .map(|n| n as u32);
        }
        // The thinking levels this model takes (see `crate::effort`).
        if let Some(t) = show.get("thinking").filter(|t| t.is_object()) {
            if !info.details.is_object() {
                info.details = json!({});
            }
            info.details["thinking"] = t.clone();
        }
    }

    /// Generic `/api/tags` reading, used when no profile parser applies.
    fn parse_tags(tags: &Value) -> Vec<ModelInfo> {
        let mut out = Vec::new();
        for m in tags["models"].as_array().cloned().unwrap_or_default() {
            let Some(name) = m["name"].as_str() else {
                continue;
            };
            let mut info = ModelInfo::basic(name);
            info.size_bytes = m["size"].as_u64();
            // A cloud model (`remote_model`) is not free (GW-18).
            if m.get("remote_model").is_none_or(Value::is_null) {
                info.pricing = Some(Pricing {
                    input_per_mtok: 0.0,
                    output_per_mtok: 0.0,
                    source: InfoSource::Local,
                });
            }
            info.capabilities.streaming = Support::Yes;
            info.details = m["details"].clone();
            out.push(info);
        }
        out
    }

    /// Download a model (blocking until complete). Caller is responsible for approval.
    pub async fn pull(&self, name: &str) -> ProviderResult<()> {
        let v = http::json(
            KIND,
            self.client
                .post(format!("{}/api/pull", self.base_url))
                .json(&json!({"model": name, "stream": false})),
        )
        .await?;
        match v["status"].as_str() {
            Some("success") => Ok(()),
            _ => Err(ProviderError::Decode(format!(
                "unexpected pull response: {v}"
            ))),
        }
    }

    /// Delete a local model. Destructive: caller is responsible for approval.
    pub async fn delete(&self, name: &str) -> ProviderResult<()> {
        http::send(
            KIND,
            self.client
                .delete(format!("{}/api/delete", self.base_url))
                .json(&json!({"model": name})),
        )
        .await?;
        Ok(())
    }

    /// Models currently loaded in memory, with their memory footprint.
    pub async fn running(&self) -> ProviderResult<Value> {
        http::json(KIND, self.client.get(format!("{}/api/ps", self.base_url))).await
    }
}

#[async_trait]
impl ModelProvider for OllamaProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let tags = http::json(KIND, self.client.get(format!("{}/api/tags", self.base_url))).await?;
        let mut out = match crate::profiles::parse_models(KIND, &tags) {
            Some(parsed) => parsed?,
            None => Self::parse_tags(&tags),
        };
        for info in &mut out {
            // /api/show gives capabilities and context length. A failure here
            // degrades to "unknown", it does not hide the model.
            match http::json(
                KIND,
                self.client
                    .post(format!("{}/api/show", self.base_url))
                    .json(&json!({"model": info.model_id})),
            )
            .await
            {
                Ok(show) => Self::apply_show(info, &show),
                Err(e) => {
                    tracing::warn!(model = %info.model_id, error = %e, "ollama /api/show failed")
                }
            }
        }
        Ok(out)
    }

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        self.chat.chat(req).await
    }

    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        self.chat.chat_stream(req).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_capabilities_and_context_from_show() {
        let mut info = ModelInfo::basic("qwen3:8b");
        let show = json!({"capabilities": ["completion", "tools"], "model_info": {"qwen3.context_length": 40960}});
        OllamaProvider::apply_show(&mut info, &show);
        assert_eq!(info.capabilities.tools, Support::Yes);
        assert_eq!(info.capabilities.vision, Support::No);
        assert_eq!(info.context_window, Some(40960));
        assert!(info.details.get("thinking").is_none());
        let thinking = json!({"values": ["low", "high"], "default": "low"});
        OllamaProvider::apply_show(&mut info, &json!({"thinking": thinking}));
        assert_eq!(info.details["thinking"], thinking);
    }
}
