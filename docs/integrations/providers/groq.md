# Groq

## Summary

GroqCloud serves open-weight models (Llama, GPT-OSS, Qwen, MiniMax, Whisper, Orpheus) through an OpenAI-compatible REST API at `https://api.groq.com/openai/v1`. AmericanAI already lists it as `ProviderKind::Groq` with that base URL. The model list returns `context_window`, which our parser already reads. Two things need handling in code: a spend-limit block comes back as HTTP 400 rather than 402 or 429, and Groq uses the custom status code 498.

Every fact below was checked on 2026-12-18 against the URL given next to it.

## Authentication

- Bearer token: `Authorization: Bearer $GROQ_API_KEY`. Source: https://console.groq.com/docs/api-reference (checked 2026-12-18)
- Key prefix or format: unconfirmed. The docs only say to create a key in the console.
- OAuth: none documented for API use. Do not use console session cookies.

## Base URL and endpoints

Base URL: `https://api.groq.com/openai/v1`. Source: https://console.groq.com/docs/openai (checked 2026-12-18)

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /chat/completions` | https://console.groq.com/docs/api-reference |
| Streaming | the same endpoint with `stream: true` (SSE) | https://console.groq.com/docs/api-reference |
| Models list | `GET /models`, `GET /models/{model}` | https://console.groq.com/docs/api-reference |
| Responses (beta) | `POST /responses` | https://console.groq.com/docs/api-reference |
| Embeddings | none documented | https://console.groq.com/docs/api-reference, https://console.groq.com/docs/models |
| Rerank | none documented | https://console.groq.com/docs/api-reference |
| Other | `/audio/transcriptions`, `/audio/translations`, `/audio/speech`, `/batches`, `/files` | https://console.groq.com/docs/api-reference |

## OpenAI compatibility

Partial (close to full for chat). Source for all items: https://console.groq.com/docs/openai (checked 2026-12-18)

- Sending `logprobs`, `logit_bias`, `top_logprobs` or `messages[].name` returns 400.
- `n` must be 1.
- `temperature: 0` is converted to 1e-8.
- Structured Outputs (`response_format: json_schema`) cannot be combined with streaming or with tool use. Source: https://console.groq.com/docs/structured-outputs (checked 2026-12-18)
- Reasoning output goes in `message.reasoning` (with `reasoning_format: parsed`, or by default on GPT-OSS) or inside `<think>` tags (with `raw`). Source: https://console.groq.com/docs/reasoning (checked 2026-12-18)

## Model discovery

- `GET /models` returns `{data:[...]}`. In the example response each item has `id`, `object`, `created`, `owned_by`, `active`, `context_window` and `public_apps`. The retrieve endpoint's example also has `max_completion_tokens`. Source: https://console.groq.com/docs/api-reference (checked 2026-12-18)
- The list has no pricing, modality or tool-support fields. Prices are published only in the docs table ("Price per 1M tokens"). Source: https://console.groq.com/docs/models (checked 2026-12-18)

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes | https://console.groq.com/docs/api-reference |
| Tools | yes. Parallel tool calls work on some models; GPT-OSS 20B/120B do not support them | https://console.groq.com/docs/tool-use |
| Vision | yes, on `qwen/qwen3.8-27b` (GA) and `meta-models/muse-spark-open` (limited preview), as `image_url` parts with a URL or base64 data URI | https://console.groq.com/docs/vision |
| JSON / structured output | `json_object` on all models. `json_schema` strict on four models, best-effort on five; not with streaming or tools | https://console.groq.com/docs/structured-outputs |
| Reasoning | yes, via `reasoning_effort`, `reasoning_format` and `include_reasoning`, depending on the model | https://console.groq.com/docs/reasoning |
| Embeddings | no (none listed) | https://console.groq.com/docs/models |
| Rerank | no | https://console.groq.com/docs/api-reference |

## Pricing and free tier

- Per-model prices per 1M tokens are in the models table. Some enterprise models show "Contact Sales". Source: https://console.groq.com/docs/models (checked 2026-12-18)
- Free and Developer tiers exist. Moving up to Developer needs a payment method, and you can return to Free at any time. Developer billing is progressive, with invoices at $1, $10, $100, $500 and $1,000 of usage, then monthly. Source: https://console.groq.com/docs/billing-faqs (checked 2026-12-18)
- Free-tier rate limits are not published as numbers in the docs, which describe only Developer base limits. Source: https://console.groq.com/docs/rate-limits (checked 2026-12-18). Treat the Free tier as limited and subject to change.

## Rate limits and usage info

- Limits apply per organization and use RPM, RPD, TPM, TPD, ASH, ASD, ITPM and OTPM. Cached tokens don't count toward them. Source: https://console.groq.com/docs/rate-limits (checked 2026-12-18)
- Response headers: `x-ratelimit-limit-requests` (RPD), `x-ratelimit-limit-tokens` (TPM), `x-ratelimit-remaining-requests`, `x-ratelimit-remaining-tokens`, `x-ratelimit-reset-requests`, `x-ratelimit-reset-tokens`. `retry-after` (seconds) is sent only on a 429. Source: https://console.groq.com/docs/rate-limits (checked 2026-12-18)
- Usage or balance API: none documented. Usage is shown only in the console dashboard. Source: https://console.groq.com/docs/billing-faqs, https://console.groq.com/docs/spend-limits (checked 2026-12-18)
- Error codes. Source: https://console.groq.com/docs/errors (checked 2026-12-18), unless another URL is given.
  - Rate limit: **429**.
  - Spend limit reached (quota): **400** with code `blocked_api_access`, returned for every key in the organization. Source: https://console.groq.com/docs/spend-limits (checked 2026-12-18)
  - Auth: **401** (missing or invalid key) and **403** (permissions).
  - Outage or capacity: **500**, **502**, **503**, and **498** (custom code: Flex tier at capacity). Groq does not charge for 5xx responses.
  - Other: 404, 413, 422 (semantic error or "model hallucination"), 424 (failed dependency, for example remote MCP auth).
  - Error body: `{"error":{"message":..., "type":...}}`.

## Status page

https://groqstatus.com. Components are listed per model. Checked 2026-12-18.

## SDK

Official SDKs are Python `groq` (`pip install groq`) and JS/TS `groq-sdk` (`npm install groq-sdk`). Source: https://console.groq.com/docs/libraries (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** keep the existing `openai_compat` adapter. The current default base URL is correct.
- **Model parsing:** `parse_model` already reads `context_window`. No pricing comes from discovery, so cost stays "unknown" unless the owner enters prices.
- **Request encoding:** avoid sending `logprobs`, `logit_bias` or `messages[].name`. Don't combine `response_format: json_schema` with `stream: true` or with tools; that returns 400. Today `encode` can do both.
- **FailureClass mapping:**
  - 429 → `RateLimited` → Transient. Honour `retry-after`.
  - 400 with `blocked_api_access` → `QuotaExhausted` → AccountUnavailable. **Gap:** `from_http` currently maps this to InvalidRequest (Fatal). Add `blocked_api_access` to the 400 body check.
  - 498 → `RateLimited` or `Server` → Transient. **Gap:** 498 currently falls into `400..=499` → InvalidRequest (Fatal). Special-case it.
  - 401/403 → Auth → AccountUnavailable.
  - 404 → ModelNotFound.
  - 413 → ContextTooLong.
  - 422 → InvalidRequest. Groq describes it as retryable, so consider Transient.
  - 500/502/503 → Server → Transient.
