# Provider integration tracker

One row per provider, aggregator or local runtime. The status words mean:

| Status | Meaning |
|---|---|
| Not started | Nothing done yet. |
| Researching | Official documentation is being read; findings go to `providers/<name>.md`. |
| In development | Adapter or catalogue entry is being written. |
| Testing | Code exists; contract tests or a live check are not finished. |
| Completed | Committed, contract-tested, and checked against the provider's real API with a real key or a real local install. |
| Blocked | Cannot be done now; the reason is in the Notes column. |

"In app today" means the provider already appears in `crates/aai-gateway/src/catalog.rs`.
That alone is not "Completed": most entries use the generic OpenAI-compatible adapter and have not been checked against each provider's live API.

Last updated: 2026-12-18.

## Major providers

| Provider | In app today | Status | Notes |
|---|---|---|---|
| OpenAI | yes | Researching | |
| Anthropic Claude | yes (native adapter) | Researching | |
| Google Gemini | yes | Researching | |
| Microsoft Azure AI Foundry / Azure OpenAI | no | Researching | Per-resource URLs and deployments. |
| xAI Grok | yes | Researching | |
| DeepSeek | yes | Researching | |
| Mistral AI | yes | Researching | |
| Cohere | yes | Researching | |
| AI21 Labs | no | Researching | |
| Amazon Bedrock | no | Researching | Needs AWS request signing or Bedrock API keys: native adapter. |
| IBM watsonx | no | Researching | |
| NVIDIA NIM | no | Researching | |
| Groq | yes | Researching | |
| Cerebras | no | Researching | |
| Together AI | yes | Researching | |
| Fireworks AI | yes | Researching | |
| DeepInfra | no | Researching | |
| Novita AI | no | Researching | |
| SambaNova | no | Researching | |
| Hyperbolic | no | Researching | |
| SiliconFlow | no | Researching | |
| Lepton AI | no | Researching | Current status being checked. |
| 01.AI (Yi) | no | Researching | Whether the API is still offered is being checked. |
| Baidu Qianfan | no | Researching | |
| Alibaba Cloud Model Studio | no | Researching | |
| Tencent Hunyuan | no | Researching | |
| Z.ai / GLM | no | Researching | |
| Moonshot AI / Kimi | no | Researching | |
| MiniMax | no | Researching | |
| AI/ML API | no | Researching | |
| Perplexity | yes | Researching | Models must be added by hand. |

## Aggregators

| Service | In app today | Status | Notes |
|---|---|---|---|
| OpenRouter | yes | Researching | |
| Hugging Face Inference Providers | yes | Researching | |
| Vercel AI Gateway | no | Researching | |
| LiteLLM (self-hosted proxy) | via Custom | Researching | |
| Cloudflare Workers AI | no | Researching | Account-specific URLs. |
| Replicate | no | Researching | May not offer a chat-compatible API. |
| Baseten | no | Researching | |

## Local runtimes

| Runtime | In app today | Status | Notes |
|---|---|---|---|
| Ollama | yes (native adapter for model management) | Researching | |
| LM Studio | yes | Researching | |
| llama.cpp (llama-server) | yes | Researching | |
| Jan | no | Researching | |
| vLLM | yes | Researching | |
| LocalAI | yes | Researching | |
| GPT4All | no | Researching | |

## Shared systems

| System | Status | Notes |
|---|---|---|
| Model catalogue (`aai-models`): discovery sync, capabilities, prices, free tiers, search, favourites, manual models | In development | |
| Fallback across accounts and providers, circuit breakers, local last resort (`aai-router`) | In development | |
| Failure types (rate limit, no credits, usage limit, auth, outage, model gone, network, server error) | In development | Builds on `aai_gateway::FailureClass`. |
| Provider management screen (accounts, tests, priorities, fallback order, spending caps, per-model limits) | Not started | Waits for the catalogue and router work. |
| Budget caps (`aai-budget`) | In development | |
| Secure keys (Windows Credential Manager, delete, never logged) | Completed | Existing `aai-gateway` secrets store in Windows Credential Manager; the database holds only references. |
