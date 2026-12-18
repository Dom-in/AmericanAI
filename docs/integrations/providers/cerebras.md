# Cerebras

## Summary

Cerebras Inference is a fast hosted service for a small set of open-weight models, with an OpenAI-compatible API at `https://api.cerebras.ai/v1`. It is **not** in `ProviderKind` today. It also has a **public, unauthenticated** model catalogue endpoint that returns pricing, context length, capabilities and per-model rate limits. New accounts get a one-time $5 trial credit, not a permanent free tier.

Every fact below was checked on 2026-12-18 against the URL given next to it.

## Authentication

- Bearer token: `Authorization: Bearer $CEREBRAS_API_KEY`. Source: https://inference-docs.cerebras.ai/api-reference/chat-completions (checked 2026-12-18)
- Keys are created on the API Keys page of the Cerebras Cloud console. Key prefix or format: unconfirmed. Source: https://inference-docs.cerebras.ai/quickstart (checked 2026-12-18)
- OAuth: none documented for API use.

## Base URL and endpoints

Base URL: `https://api.cerebras.ai/v1`. Source: https://inference-docs.cerebras.ai/resources/openai (checked 2026-12-18)

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` | https://inference-docs.cerebras.ai/api-reference/chat-completions |
| Streaming | the same endpoint with `stream: true` | https://inference-docs.cerebras.ai/api-reference/chat-completions |
| Models list (authenticated) | `GET /v1/models` | https://inference-docs.cerebras.ai/api-reference/models |
| Models list (public, no key) | `GET https://api.cerebras.ai/public/v1/models` and `/public/v1/models/{model_id}`, optional `?format=openrouter` or `huggingface` | https://inference-docs.cerebras.ai/api-reference/models/public-models |
| Embeddings | none documented (unconfirmed) | n/a |
| Rerank | none documented (unconfirmed) | n/a |

## OpenAI compatibility

Partial (close to full for chat). Source: https://inference-docs.cerebras.ai/resources/openai (checked 2026-12-18), unless another URL is given.

- Only `n: 1` is supported.
- External HTTPS image URLs are rejected. Send base64 PNG or JPEG data URIs instead.
- Do not send `tool_stream`; plain `stream: true` works.
- `gpt-oss-120b` rejects a request that has both `tools` and `response_format`.
- `json_object` requires `stream: false`. Source: https://inference-docs.cerebras.ai/api-reference/chat-completions (checked 2026-12-18)
- `stream_options` is not in the documented schema (unconfirmed).
- `max_completion_tokens` is accepted, with `max_tokens` as an alias. Source: https://inference-docs.cerebras.ai/api-reference/chat-completions (checked 2026-12-18)
- Extra response fields: `time_info` (queue, prompt and completion times) and `message.reasoning`. Source: https://inference-docs.cerebras.ai/api-reference/chat-completions (checked 2026-12-18)

## Model discovery

- `GET /v1/models` (authenticated) returns only `id`, `object`, `created` and `owned_by`. Source: https://inference-docs.cerebras.ai/api-reference/models (checked 2026-12-18)
- `GET /public/v1/models` (no key) in its default format returns, per model:
  - `name`, `description`, `deprecated`, `preview`, `quantization`
  - `pricing.prompt` and `pricing.completion` (USD per token, as strings)
  - `capabilities.{streaming, function_calling, structured_outputs, vision, json_mode, tools, tool_choice, parallel_tool_calls, response_format, reasoning}`
  - `architecture.modality`
  - `limits.{max_context_length, max_completion_tokens, requests_per_minute, tokens_per_minute}`

  With `?format=openrouter` it returns `context_length`, `max_output_length`, `input_modalities`, `output_modalities`, `pricing.{prompt, completion, ...}` and `supported_features`. Source: https://inference-docs.cerebras.ai/api-reference/models/public-models (checked 2026-12-18)

## Capabilities

Source for the first five rows: https://inference-docs.cerebras.ai/api-reference/chat-completions (checked 2026-12-18)

| Capability | Status |
|---|---|
| Streaming | yes |
| Tools | yes: `tools`, `tool_choice` (`none`, `auto`, `required`, or a named function), `parallel_tool_calls` |
| Vision | depends on the model; base64 data URIs only (https://inference-docs.cerebras.ai/resources/openai) |
| JSON / structured output | yes: `response_format` `json_schema` or `json_object` |
| Reasoning | yes: `reasoning_effort`, `reasoning_format`, `clear_thinking` (varies by model); output in `message.reasoning` |
| Embeddings | unconfirmed (not documented) |
| Rerank | unconfirmed (not documented) |

## Pricing and free tier

- Pricing page: https://www.cerebras.ai/pricing. The per-token figures did not survive text extraction. Use the `pricing` field of the public models endpoint instead. Checked 2026-12-18.
- Free Trial: a one-time $5 promotional credit after you add a valid payment method. It expires 30 days after activation, and you are not automatically enrolled in paid usage. When it expires or runs out, API and Playground access pause until you buy PayGo credits. Source: https://www.cerebras.ai/pricing, https://inference-docs.cerebras.ai/support/rate-limits (checked 2026-12-18)
- Free Trial per-model limits are published. For example, `gpt-oss-120b` allows 5 RPM, 30K uncached TPM and 1M TPD. Source: https://inference-docs.cerebras.ai/support/rate-limits (checked 2026-12-18)
- This is **not** a permanent free tier.

## Rate limits and usage info

- Limits apply per organization and per model (RPM, RPH, RPD, TPM, TPH, TPD). They use a token-bucket algorithm with separate "uncached TPM" and "total TPM" buckets. If `max_completion_tokens` is unset, about 16K output tokens are reserved per request. Source: https://inference-docs.cerebras.ai/support/rate-limits (checked 2026-12-18)
- Rate-limit response headers: unconfirmed; none are documented. Source: https://inference-docs.cerebras.ai/support/rate-limits, https://inference-docs.cerebras.ai/console/usage-monitoring (checked 2026-12-18)
- Usage or balance API: none documented. Usage is in the console Analytics tab, with CSV export. Source: https://inference-docs.cerebras.ai/console/usage-monitoring (checked 2026-12-18)
- Error codes. Source: https://inference-docs.cerebras.ai/support/error (checked 2026-12-18)
  - Codes listed: 400 BadRequest, 401 Authentication, 402 PaymentRequired, 403 PermissionDenied, 404 NotFound, 413 ContentTooLarge, 422 Unprocessable, 429 RateLimit, 500 InternalServer, 503 ServiceUnavailable.
  - Rate limit: **429**. The message says whether the uncached or the total token limit was hit.
  - Quota or credit exhausted: probably **402**, but the docs give no description for it (unconfirmed).
  - Auth: **401** and **403**.
  - Outage: **500** and **503**.
  - The JSON error body shape is not documented (unconfirmed).

## Status page

https://status.cerebras.ai ("Cerebras Inference Status"; components listed per model plus Developer Console). Checked 2026-12-18.

## SDK

Python `cerebras_cloud_sdk` and Node `@cerebras/cerebras_cloud_sdk`. Source: https://inference-docs.cerebras.ai/quickstart (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** reuse `openai_compat` and add a `ProviderKind::Cerebras` with base URL `https://api.cerebras.ai/v1`.
- **Discovery:** the authenticated `/v1/models` gives ids only. For metadata, call `https://api.cerebras.ai/public/v1/models?format=openrouter`. The existing parser already reads `context_length` and OpenRouter-style `pricing.prompt`/`completion` strings. Vision would need `input_modalities` read at the top level (the parser looks under `architecture`).
  - Alternatively, parse the default format: `limits.max_context_length` and `capabilities.*`.
  - Either way it needs a small per-vendor hook, because the metadata URL differs from `{base}/models`.
- **Request encoding:** set `max_completion_tokens` (supported) so the ~16K default reservation doesn't eat rate-limit budget. Send images as data URIs.
- **FailureClass mapping:**
  - 429 → RateLimited → Transient. No documented retry header, so use backoff.
  - 402 → QuotaExhausted → AccountUnavailable. The trial-credit exhaustion code itself is unconfirmed.
  - 401/403 → Auth → AccountUnavailable.
  - 404 → ModelNotFound.
  - 413 → ContextTooLong (Cerebras also uses 413 for oversized image payloads).
  - 500/503 → Server → Transient.
