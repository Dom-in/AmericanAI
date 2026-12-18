# NVIDIA NIM

## Summary

NVIDIA NIM comes in two forms:

1. **API catalog (build.nvidia.com):** hosted endpoints at `https://integrate.api.nvidia.com/v1`. "All NIM model endpoints … implement the OpenAI Chat Completions API." It is a **free trial tier for prototyping**; production use needs an NVIDIA AI Enterprise licence.
2. **Self-hosted NIM containers:** an OpenAI-compatible server (vLLM or SGLang underneath) on the user's own GPUs. The docs' examples use `http://localhost:8000/v1`, and no client API key is described.

Neither form is in `ProviderKind` today. Self-hosted NIM works now through `Custom` or something like `Vllm`.

Every fact below was checked on 2026-12-18 against the URL given next to it.

## Authentication

- **Hosted:** `Authorization: Bearer $NVIDIA_API_KEY`. Generate keys at build.nvidia.com/settings. Source: https://build.nvidia.com/llms.txt, https://docs.api.nvidia.com/nim/reference/deepseek-ai-deepseek-v4-flash-infer (checked 2026-12-18)
- Signing up makes you a member of the NVIDIA Developer Program. Source: https://docs.api.nvidia.com/nim/docs/api-quickstart (checked 2026-12-18)
- Key prefix (for example `nvapi-`): unconfirmed in official docs.
- **Self-hosted:** client authentication is not described for the OpenAI-style endpoints, and the examples send no auth header. `NGC_API_KEY` is only for downloading models from NGC. Source: https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html, https://docs.nvidia.com/nim/large-language-models/latest/configuration.html (checked 2026-12-18)
- OAuth: none documented.

## Base URL and endpoints

Hosted base URL: `https://integrate.api.nvidia.com/v1`. Source: https://build.nvidia.com/llms.txt (checked 2026-12-18)

| Purpose | Hosted | Self-hosted | Source (checked 2026-12-18) |
|---|---|---|---|
| Chat | `POST /v1/chat/completions` | `POST /v1/chat/completions` (also `/v1/completions`, plus an Anthropic-style `/v1/messages`) | https://docs.api.nvidia.com/nim/reference/llm-apis, https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html |
| Streaming | `stream: true`, data-only SSE ending `data: [DONE]` | supported | https://docs.api.nvidia.com/nim/reference/deepseek-ai-deepseek-v4-flash-infer, https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html |
| Models list | `GET https://integrate.api.nvidia.com/v1/models` | `GET /v1/models` (loaded models only) | https://docs.nvidia.com/nim-operator/guardrail, https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html |
| Embeddings | `POST https://integrate.api.nvidia.com/v1/embeddings` (some models need `input_type` of `query` or `passage`) | separate Retriever embedding NIM (unconfirmed path) | https://docs.api.nvidia.com/nim/reference/nvidia-nv-embedqa-e5-v5-infer |
| Rerank | `POST https://ai.api.nvidia.com/v1/retrieval/nvidia/{model}/reranking`, for example `.../nemotron-3.5-rerank-8b/reranking` | Reranking NIM `/v1/ranking` (unconfirmed) | https://docs.api.nvidia.com/nim/reference/nvidia-nemotron-3_5-rerank-8b-infer |
| Health and metadata | n/a | `GET /v1/health/ready`, `/v1/metadata`, `/v1/version` | https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html |

## OpenAI compatibility

Partial, and it varies by model.

- **Hosted:** the catalogue says every model endpoint implements OpenAI Chat Completions. Source: https://build.nvidia.com/llms.txt (checked 2026-12-18)
- Per-model schemas are strict. For example, the DeepSeek-V4-Flash schema:
  - has `additionalProperties: false`;
  - lists only `messages`, `model`, `temperature`, `top_p`, `max_tokens`, `reasoning_effort`, `seed` and `stream`;
  - shows `tools` only in example snippets.
  - Source: https://docs.api.nvidia.com/nim/reference/deepseek-ai-deepseek-v4-flash-infer (checked 2026-12-18)
- **Hosted quirk:** a request can return **HTTP 202 "result pending"**. You then poll using the `NVCF-REQID` response header, and `NVCF-STATUS` gives the state. The polling URL is not documented on that page (unconfirmed). Source: same page (checked 2026-12-18)
- Hosted error body: `{type, title, status, detail, instance, requestId}` (problem-JSON style), not OpenAI's `{error:{...}}`. Source: same page (checked 2026-12-18)
- Embeddings take non-OpenAI fields `input_type` and `truncate`. Source: https://docs.api.nvidia.com/nim/reference/nvidia-nv-embedqa-e5-v5-infer (checked 2026-12-18)
- **Self-hosted:** an "OpenAI-compatible inference API". Features depend on the engine (vLLM or SGLang). Source: https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html (checked 2026-12-18)

## Model discovery

- **Hosted:** `GET /v1/models` exists. Source: https://docs.nvidia.com/nim-operator/guardrail (checked 2026-12-18)
  - Response fields: unconfirmed (not documented on the pages checked).
  - build.nvidia.com publishes a paged model list (`/models.md?page=N`) for reading by people or agents. Source: https://build.nvidia.com/llms.txt (checked 2026-12-18)
  - Hosted model ids "can change or be deprecated without notice". Source: https://docs.nvidia.com/aiq-blueprint/latest/customization/swapping-models.html (search snippet; checked 2026-12-18, unconfirmed in full text)
- **Self-hosted:** `/v1/models` lists the loaded model. The id is `NIM_SERVED_MODEL_NAME` if set. The context length is configurable through `NIM_MAX_MODEL_LEN`; whether it appears in the response (for example as `max_model_len`) is unconfirmed. Source: https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html, https://docs.nvidia.com/nim/large-language-models/latest/configuration.html (checked 2026-12-18)
- No pricing is exposed. The hosted service is a trial, and self-hosted runs on the user's own hardware.

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes | https://docs.api.nvidia.com/nim/reference/deepseek-ai-deepseek-v4-flash-infer, https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html |
| Tools | self-hosted: "Supports streaming and tool calling". Hosted: per model, shown in snippets | https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html |
| Vision | per model (vision-language NIMs exist); unconfirmed for the hosted chat schema | n/a |
| JSON / structured output | self-hosted: guided decoding (`guided_json` and related). Placement changed across versions (`nvext` before, top level later); check the version you run | https://archive.docs.nvidia.com/nim/large-language-models/1.15.0/structured-generation.html (search snippet; unconfirmed in full text) |
| Reasoning | per model, for example `reasoning_effort` `none`, `high` or `max` on DeepSeek-V4-Flash | https://docs.api.nvidia.com/nim/reference/deepseek-ai-deepseek-v4-flash-infer |
| Embeddings | yes | https://docs.api.nvidia.com/nim/reference/nvidia-nv-embedqa-e5-v5-infer |
| Rerank | yes (hosted retrieval endpoint) | https://docs.api.nvidia.com/nim/reference/nvidia-nemotron-3_5-rerank-8b-infer |

## Pricing and free tier

- Hosted: "All models offer a free trial tier with no credit card required." Source: https://build.nvidia.com/llms.txt (checked 2026-12-18)
- Developer Program members get "free access to NIM API endpoints for prototyping". Source: https://docs.api.nvidia.com/nim/docs/product (checked 2026-12-18)
- "Using NIM in production requires an NVIDIA AI Enterprise license", starting at $4,500 per GPU per year. Production means any use beyond development, testing, research or evaluation, including serving real end users. Source: https://docs.api.nvidia.com/nim/docs/product (checked 2026-12-18)
- Trial credits and RPM figures (for example "1,000 credits" or "40 RPM") appear only in NVIDIA developer-forum posts, not in docs, so they are unconfirmed.
- **AmericanAI implication:** the hosted catalogue is a trial for evaluation, not a production backend for end users. Say so in the UI.

## Rate limits and usage info

- Hosted rate limits: not documented (unconfirmed).
- Rate-limit headers: unconfirmed.
- Usage or balance API: none documented.
- Hosted status codes, from a per-model reference page: **200**, **202** (pending; poll with `NVCF-REQID`), **422** (validation failed) and **500** (invocation ended with an error). 401, 402, 403 and 429 are not documented on that page, although forum posts report 429 on the free tier (unconfirmed). Source: https://docs.api.nvidia.com/nim/reference/deepseek-ai-deepseek-v4-flash-infer (checked 2026-12-18)
- Self-hosted: `/v1/health/ready` returns 200 once the model is loaded. Source: https://docs.nvidia.com/nim/large-language-models/latest/api-reference.html (checked 2026-12-18)

## Status page

Unconfirmed: no official NVIDIA API catalog status page was found in the docs checked (2026-12-18).

## SDK

No NVIDIA-specific SDK is required. The catalogue says to point an OpenAI SDK client at `https://integrate.api.nvidia.com/v1`. Source: https://build.nvidia.com/llms.txt (checked 2026-12-18)

## Integration notes for AmericanAI

- **Hosted:** reuse `openai_compat`. Add `ProviderKind::NvidiaNim` with base URL `https://integrate.api.nvidia.com/v1` and a required key. Add a catalogue note that it is a free trial for prototyping and that production needs an NVIDIA AI Enterprise licence.
  - **Gap:** handle **HTTP 202 pending** responses. Until the polling endpoint is confirmed, treat 202 as `Unsupported` or Transient rather than a success with an empty body. The current `http::json` would likely fail to decode it.
  - Expect strict schemas on some models: unknown fields may cause a 422.
- **Self-hosted:** reuse `openai_compat` as a local kind. Suggested default `http://localhost:8000/v1` (docs examples), no key, `local: true`.
  - This clashes with the vLLM default port, so probing must tell them apart. `GET /v1/metadata` or `/v1/version` is NIM-specific.
  - Tool calling may need server-side configuration (unconfirmed for the latest version).
- **FailureClass mapping (hosted):**
  - 401/403 → Auth → AccountUnavailable (codes unconfirmed for NVIDIA).
  - 429 → RateLimited → Transient.
  - 402 → QuotaExhausted (unconfirmed for NVIDIA).
  - 422 → InvalidRequest (Fatal), or ContextTooLong when `detail` mentions length.
  - 500/502/503 → Server → Transient.
  - 202 → new handling, as above.
  - 404 → ModelNotFound. Hosted ids can disappear, so mark the model unavailable on rediscovery.
