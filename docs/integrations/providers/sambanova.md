# SambaNova Cloud

## Summary

SambaCloud is SambaNova's hosted inference service on its own RDU hardware.
SambaStack is the same API deployed on-premises. The API is OpenAI-compatible,
and an Anthropic Messages endpoint is also offered. The docs state: "All
SambaCloud models are Preview models: they are intended for evaluation
purposes and developer experimentation only, and should not be used in
production environments. These models have limited capacity and may be removed
at short notice." Source: https://docs.sambanova.ai/docs/en/models/rate-limits
(checked 2026-12-18). Status: **active**.

## Authentication

- Header: `Authorization: Bearer <API key>`. Source:
  https://docs.sambanova.ai/docs/en/get-started/api-keys-urls (checked 2026-12-18)
- Keys are generated in the SambaCloud portal at https://cloud.sambanova.ai/apis.
  They cannot be viewed again after creation, and a user can hold up to 25
  keys. Same source. The key format/prefix is not documented: **unconfirmed**.
- No OAuth for API use is documented.

## Base URL and endpoints

Base URL: `https://api.sambanova.ai/v1`. Source:
https://docs.sambanova.ai/docs/en/get-started/api-keys-urls (checked 2026-12-18)

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` | https://docs.sambanova.ai/docs/en/get-started/api-keys-urls |
| Streaming | same, `stream: true`; `stream_options.include_usage` supported | https://docs.sambanova.ai/docs/api-reference/chat-completions/create-chat-based-completion |
| Responses API | `POST /v1/responses` | https://docs.sambanova.ai/docs/en/features/openai-compatibility |
| Anthropic Messages | `POST /v1/messages`, `POST /v1/messages/count_tokens` | https://docs.sambanova.ai/docs/en/api-reference/using-the-api/api-error-codes |
| Models list | `GET /v1/models`; single model `GET /v1/models/{model_id}` | https://docs.sambanova.ai/docs/api-reference/models/get-environments-available-model-list-metadata |
| Embeddings | `POST /v1/embeddings` (example model `E5-Mistral-7B-Instruct`) | https://docs.sambanova.ai/docs/en/features/embeddings |
| Rerank | none found in the docs: **unconfirmed / probably not offered** | docs search, checked 2026-12-18 |

## OpenAI compatibility

**Partial, and strict.** The docs say the APIs are "designed to be compliant
with OpenAI client libraries". Documented differences
(https://docs.sambanova.ai/docs/en/features/openai-compatibility, checked 2026-12-18):

- **Unknown top-level parameters return HTTP 400** (`unknown_parameter`) on
  `/v1/chat/completions`, `/v1/completions` and `/v1/embeddings`. They are not
  silently ignored. Unknown fields inside fixed objects such as `stream_options`
  also return 400. Source:
  https://docs.sambanova.ai/docs/en/api-reference/using-the-api/api-error-codes
- `presence_penalty` and `frequency_penalty` accept only `0`; any other value
  returns 400.
- `n` is limited to 1–8, and `n > 1` with tools returns 400.
- No `system_fingerprint` in responses.
- `logit_bias` support depends on the deployment and returns 400 where
  unsupported.
- Extra parameter: `top_k`.
- Some chat errors currently come back "flat" (`error`, `error_type`,
  `error_param`, `error_code` at top level), not nested in `error{}`.
- In streaming mode a chunk can carry several tokens.

## Model discovery

Yes. `GET /v1/models` returns `data[]` with these fields
(https://docs.sambanova.ai/docs/api-reference/models/get-environments-available-model-list-metadata,
checked 2026-12-18):

| Field | Meaning |
|---|---|
| `id`, `object`, `owned_by` | standard |
| `context_length` | context window |
| `max_completion_tokens` | max output |
| `pricing.prompt`, `pricing.completion` | **USD per token** (numbers) |
| `pricing.duration_per_hour` | for audio-input models |
| `pricing.input_cache_read`, `pricing.input_cache_write` | added per the SambaCloud release notes, https://docs.sambanova.ai/docs/en/release-notes/sambacloud |
| `sn_metadata` | vendor extras |

No modality or tool-support flags are documented in the list. Modalities per
model are on https://docs.sambanova.ai/docs/en/models/sambacloud-models
(checked 2026-12-18).

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes, with `stream_options.include_usage` | https://docs.sambanova.ai/docs/api-reference/chat-completions/create-chat-based-completion |
| Tools | yes (`tools`, `tool_choice`, `parallel_tool_calls`) | same |
| JSON / structured output | `response_format` `json_object` and `json_schema` (with `strict`) | same; https://docs.sambanova.ai/docs/en/features/function-calling |
| Reasoning | `reasoning_effort` (minimal…max), per model | same; https://docs.sambanova.ai/docs/en/build/reasoning |
| Vision | yes on some models (for example `gemma-4-31B-it`: text and image) | https://docs.sambanova.ai/docs/en/models/sambacloud-models |
| Embeddings | yes | https://docs.sambanova.ai/docs/en/features/embeddings |
| Rerank | not documented | — |

## Pricing and free tier

- Pricing: https://cloud.sambanova.ai/pricing (linked from the docs; checked
  2026-12-18). Machine-readable per-token prices also come from `/v1/models`.
- **Free tier:** applies "when there is no payment method linked with your
  account". Limits per model are 20 RPM, 20 RPD and 200,000 tokens per day,
  for example on `gpt-oss-120b` and `gemma-4-31B-it`. The **Developer tier**
  applies once a payment method is linked: 60 RPM, 12,000 RPD, and 20M tokens
  per day across all models. Source:
  https://docs.sambanova.ai/docs/en/models/rate-limits (checked 2026-12-18).
  These values can change; they are not a permanent guarantee.
- When credit runs out, the docs show `Error code: 402 - A payment method is
  required`. Source:
  https://docs.sambanova.ai/docs/en/integrations/llm-cli (checked 2026-12-18)

## Rate limits and usage info

Response headers are present on every response
(https://docs.sambanova.ai/docs/en/models/rate-limits, checked 2026-12-18):
- `x-ratelimit-limit-requests`, `x-ratelimit-remaining-requests`,
  `x-ratelimit-reset-requests` (per minute)
- `x-ratelimit-limit-requests-day`, `x-ratelimit-remaining-requests-day`,
  `x-ratelimit-reset-requests-day` (per day)

The `rate_limit_*` codes say to wait for `Retry-After`.

Usage or balance API: none documented (**unconfirmed**). Usage is shown in the
portal.

Error codes (https://docs.sambanova.ai/docs/en/api-reference/using-the-api/api-error-codes, checked 2026-12-18):

| HTTP | Code | Meaning |
|---|---|---|
| 400 | `context_length_exceeded` | prompt and output too long |
| 400 | `model_not_found` | unknown model id |
| 400 | `unknown_parameter`, `unsupported_parameter` | strict validation |
| 401 | `invalid_authentication` | bad or expired key |
| 402 | (no code given) | "A payment method is required" (no credit) |
| 408 | `request_timeout`, `stream_idle_timeout` | the latter arrives as the last SSE event after HTTP 200 |
| 410 | `model_deprecated` | model removed |
| 429 | `rate_limit_per_minute` / `_hourly` / `_daily` / `rate_limit_requests` | rate limits, with `Retry-After` |
| 429 | `insufficient_quota` | documented as "Rate limit exceeded. Upgrade your plan for higher quota." |
| 500 | `internal_server_error` | |
| 503 | `maintenance`, `model_overloaded` (no `Retry-After`) | outage or overload |
| 503 | `model_not_available`, `model_no_serving_capacity` | no deployment for this model or plan; "retrying usually doesn't help" |

## Status page

https://status.sambanova.ai (page title "SambaCloud Status"; checked 2026-12-18).

## SDK

The official `sambanova` package (`pip install sambanova`,
`npm install sambanova`); the OpenAI SDK also works. Source:
https://docs.sambanova.ai/docs/en/build/sn-sdk (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** `openai_compat` with base `https://api.sambanova.ai/v1` works
  for chat, streaming and discovery. `parse_model` already reads
  `context_length` and `pricing.prompt`/`completion` (USD per token,
  multiplied by 1e6), so prices and context should come through.
- **Strict parameter validation is the main risk.** Any field our adapter sends
  that is not in SambaNova's reference fails the request with 400. Audit the
  request body: `stream_options: {include_usage: true}` is documented and OK.
  Do not send non-zero `presence_penalty`/`frequency_penalty`, and send no
  vendor-specific extras.
- **Classification gaps in `ProviderError::from_http`:**
  - 429 with `insufficient_quota` is classed as `QuotaExhausted`, but SambaNova
    documents it as a rate limit ("Upgrade your plan for higher quota"). Treat
    it as `RateLimited` (Transient) for SambaNova, or the account is benched
    for no reason.
  - 400 `model_not_found` and 410 `model_deprecated` become `InvalidRequest`
    (Fatal). They should be `ModelNotFound` (ModelIncompatible), so the router
    tries another model.
  - 503 `model_not_available` / `model_no_serving_capacity` become `Server`
    (Transient), but retrying the same model does not help. They should be
    `ModelIncompatible`.
  - 402 maps to `QuotaExhausted`, which is correct.
  - `stream_idle_timeout` arrives inside a 200 stream. The streaming parser
    must surface it as `Timeout` (Transient).
- Recommended `FailureClass` mapping: 401 → AccountUnavailable; 402 →
  AccountUnavailable; 429 (all codes) → Transient (honor `Retry-After`); 408 →
  Transient; 400 `context_length_exceeded` → ModelIncompatible; 400
  `model_not_found` / 410 → ModelIncompatible; 503 `maintenance` /
  `model_overloaded` / 500 → Transient; 503 `model_not_available` /
  `model_no_serving_capacity` → ModelIncompatible; other 400 → Fatal.
- Because all models are "Preview" and "may be removed at short notice", rely
  on rediscovery to mark vanished models.
