# OpenRouter

## Summary

OpenRouter is a hosted aggregator: one API key, one OpenAI-style API, hundreds
of models from many vendors, with routing and failover between the upstream
providers that serve each model. It is already in the catalogue
(`ProviderKind::OpenRouter`, base URL `https://openrouter.ai/api/v1`, OpenAI
chat protocol). Its model list carries per-token prices, context length and
`supported_parameters`, so AmericanAI can price requests without an owner
override. It has free `:free` model variants with daily request caps, and a
key endpoint that reports spend, limits and the free-model counter.

All facts below were checked 2026-12-18 against official OpenRouter
documentation, linked per section.

## Authentication

- Header: `Authorization: Bearer <OPENROUTER_API_KEY>`. Clients built on the
  Anthropic SDK may send the key as `x-api-key` instead.
  Source: https://openrouter.ai/docs/api-reference/authentication (checked 2026-12-18)
- Key format: `sk-or-v1-` followed by 64 lowercase hex characters (73
  characters in total). Same source.
- Optional attribution headers: `HTTP-Referer` (app URL) and
  `X-OpenRouter-Title` (`X-Title` is also accepted).
  Source: https://openrouter.ai/docs/api-reference/overview (checked 2026-12-18)
- OAuth: OpenRouter documents an OAuth PKCE flow through which an app can
  obtain an API key for a user (the authentication page links to it). Its
  endpoints and parameters were **unconfirmed** in this check
  (guide: https://openrouter.ai/docs/guides/overview/auth/oauth). It issues an
  ordinary API key, not a consumer-subscription session, so it would fit an
  "API key obtained by OAuth" flow if ever wanted.
- Two privileged key types exist: a management key or admin-created personal
  key is required for `GET /api/v1/credits`.
  Source: https://openrouter.ai/docs/api-reference/limits (checked 2026-12-18)

## Base URL and endpoints

Base URL: `https://openrouter.ai/api/v1`.
Source: https://openrouter.ai/docs/api-reference/overview (checked 2026-12-18)

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /api/v1/chat/completions` | https://openrouter.ai/docs/api-reference/overview |
| Responses API | `POST /api/v1/responses` | same |
| Streaming | `stream: true` on chat, SSE | https://openrouter.ai/docs/api-reference/streaming |
| Models list | `GET /api/v1/models` | https://openrouter.ai/docs/guides/overview/models |
| Embeddings | `POST /api/v1/embeddings`; models at `GET /api/v1/embeddings/models` | https://openrouter.ai/docs/api-reference/overview |
| Rerank | `POST /api/v1/rerank` (required body: `model`, `query`, `documents`); models at `GET /api/v1/rerank/models` | https://openrouter.ai/docs/api/api-reference/rerank/create-rerank (response schema **unconfirmed**) |
| Generation stats | `GET /api/v1/generation?id=<id>` | https://openrouter.ai/docs/api-reference/overview |
| Key spend and limits | `GET /api/v1/key` | https://openrouter.ai/docs/api-reference/limits |
| Account credits | `GET /api/v1/credits` (management key) | same |

The overview also lists images, speech, transcription, video, batch and other
endpoints; they are out of scope for AmericanAI today.

## OpenAI compatibility

**Full for chat completions, with additions.** OpenRouter "normalizes the
schema across models and providers".
Source: https://openrouter.ai/docs/api-reference/overview (checked 2026-12-18)

Differences that matter:

- Extra request fields: `models`, `route`, `provider`, `plugins`, `debug`, and
  sampling parameters `top_k`, `min_p`, `top_a`, `repetition_penalty`.
  Unsupported parameters are ignored, not rejected.
- `finish_reason` is normalised to `tool_calls`, `stop`, `length`,
  `content_filter` or `error`; the raw value is in `native_finish_reason`.
- Usage is always returned, including `cost`, `is_byok`, `cost_details`,
  `prompt_tokens_details.cached_tokens` and
  `completion_tokens_details.reasoning_tokens`. In a stream it arrives once, in
  the last chunk before `[DONE]`.
- The stream may contain SSE comment lines such as `: OPENROUTER PROCESSING`
  that must be skipped.
  Source: https://openrouter.ai/docs/api-reference/streaming (checked 2026-12-18)
- **Errors can arrive with HTTP 200.** Mid-stream, the final chunk carries a
  top-level `error` object (for example `{"code":502,...}`) and a choice with
  `finish_reason: "error"`. A stream whose only event is an error must be
  treated as a failure. Same source; the errors page also says errors during
  generation can appear with status 200:
  https://openrouter.ai/docs/api-reference/errors (checked 2026-12-18)
- Error body: `{"error": {"code": <number>, "message": "...", "metadata": {...}}}`.
  Same source.

## Model discovery

`GET /api/v1/models` returns `{"data": [...]}`. Fields per model:
Source: https://openrouter.ai/docs/guides/overview/models (checked 2026-12-18)

- `id`, `canonical_slug`, `name`, `created`, `description`
- `context_length` (tokens)
- `architecture`: `input_modalities`, `output_modalities`, `tokenizer`,
  `instruct_type`
- `pricing` (USD per token, request or unit): `prompt`, `completion`,
  `request`, `image`, `web_search`, `internal_reasoning`, `input_cache_read`,
  `input_cache_write`, optional `overrides` (long-context or time-based rates)
- `top_provider`: `context_length`, `max_completion_tokens`, `is_moderated`
- `per_request_limits`, `supported_parameters` (string array),
  `default_parameters`, `expiration_date` (deprecation), optional `benchmarks`

`supported_parameters` uses the request parameter names, which include
`tools`, `tool_choice`, `response_format`, `structured_outputs`, `reasoning`,
`include_reasoning`.
Source: https://openrouter.ai/docs/api-reference/parameters (checked 2026-12-18).
That the models list uses exactly these names is **unconfirmed** by that page,
but the existing parser already relies on it.

Free variants are listed as separate model ids ending in `:free` (with zero
prices). The `:free` naming convention is referenced in the limits page
(https://openrouter.ai/docs/api-reference/limits, checked 2026-12-18).

## Capabilities

- Streaming: yes, all models (SSE). Source: overview page above.
- Tools: yes, per model; see `supported_parameters` containing `tools`.
- Vision: per model; `architecture.input_modalities` contains `image`.
- JSON / structured output: `response_format` and `structured_outputs`
  parameters, per model.
- Reasoning: `reasoning`, `reasoning_effort`, `include_reasoning` parameters;
  reasoning tokens reported in usage and priced via `internal_reasoning`.
- Embeddings: yes (`/embeddings`).
- Rerank: yes (`/rerank`).

Sources: https://openrouter.ai/docs/api-reference/parameters and
https://openrouter.ai/docs/api-reference/overview (checked 2026-12-18).

## Pricing and free tier

- Official prices: per model, in the models API and on the model pages
  (https://openrouter.ai/models). Prices in the API are USD per token, as
  strings.
- Credits are prepaid. Card purchases carry a 5.5% fee ($0.80 minimum), crypto
  5%. Unused credits may be expired one year after purchase; refunds only
  within 24 hours.
  Source: https://openrouter.ai/docs/faq (checked 2026-12-18)
- Free models (`:free`): 20 requests per minute; 50 requests per day if less
  than 10 credits have ever been purchased, 1000 per day with at least 10. The
  daily tier depends on all-time purchases, not on `is_free_tier`. BYOK
  requests are not counted against the free-model counter.
  Source: https://openrouter.ai/docs/api-reference/limits (checked 2026-12-18)
- A negative credit balance can produce `402` even for free models.
  Same source.
- Free models are a promotion per model, not a guarantee: a model can lose its
  `:free` variant at any time. Do not present them as "free forever".
- BYOK: a monthly fee-free allowance by plan; above it, 5% of the model's
  normal OpenRouter cost. Source: FAQ above.

## Rate limits and usage info

- `GET /api/v1/key` returns `label`, `limit`, `limit_reset`,
  `limit_remaining`, `include_byok_in_limit`, `budgets`, `effective_budget`,
  `usage`, `usage_daily`, `usage_weekly`, `usage_monthly`, `byok_usage*`,
  `is_free_tier`, and `free_model_daily_requests` (`used`, `limit`,
  `remaining`). It does not return the account balance; `GET /api/v1/credits`
  does, with a management key.
  Source: https://openrouter.ai/docs/api-reference/limits (checked 2026-12-18)
- Rate-limit headers: OpenRouter-side free-model limits return
  `X-RateLimit-*` headers; honour `Retry-After` when present. The exact header
  names are **unconfirmed**. Same source.
- Error codes (https://openrouter.ai/docs/api-reference/errors, checked 2026-12-18):
  - `400` bad request; `401` invalid credentials (disabled or invalid key,
    expired OAuth session)
  - `402` insufficient credits. Exception: `error.metadata.limit_source ==
    "openrouter_in_flight_budget"` is transient (wait for `Retry-After`);
    `reason: "weight_exceeds_budget"` means this single request is too large.
    Source: limits page.
  - `403` forbidden: insufficient permissions, guardrail block, moderation
    flag, or a key/workspace budget (wait until `resets_at`).
  - `408` timeout
  - `429` rate limited (`error_type: "rate_limit_exceeded"`); for `:free`
    models this also covers the exhausted daily cap.
  - `502` chosen model down or invalid upstream response
  - `503` no available provider meets the routing requirements

## Status page

`https://status.openrouter.ai` is linked by third-party monitors as the
official page; the fetch returned only the word "OpenRouter", so its contents
and official status are **unconfirmed** (checked 2026-12-18).

## SDK

OpenRouter publishes its own TypeScript and Python SDKs
(https://openrouter.ai/docs/client-sdks/python/sdks/rerank, checked 2026-12-18)
and documents use of the OpenAI SDKs with the base URL above. AmericanAI needs
no SDK; plain HTTP via `reqwest` is enough.

## Integration notes for AmericanAI

- **Adapter:** keep using `openai_compat`. Chat, streaming, tools, usage and
  model discovery already fit. The parser in
  `crates/aai-gateway/src/providers/openai_compat.rs` already reads
  `context_length`, `top_provider.max_completion_tokens`,
  `pricing.prompt`/`completion` (per token, multiplied by 1e6),
  `supported_parameters` and `architecture.input_modalities`.
- **SSE comments:** `sse.rs` only takes `data:` lines, so `: OPENROUTER
  PROCESSING` should already be ignored. Worth a contract test.
- **In-band errors:** the adapter maps any top-level `error` object (stream or
  non-stream) to `from_http(500, ...)`, which classifies as `Server` →
  Transient. OpenRouter puts the real code in `error.code`; passing that code
  to `from_http` would make a mid-stream 402 or 429 classify correctly.
- **Free-model cap:** a `429` on a `:free` model after the daily cap is hit is
  not cured by backoff until the next UTC day. A small OpenRouter-specific
  check (`free_model_daily_requests.remaining == 0` from `GET /key`, or the
  `X-RateLimit-Remaining` header reaching 0) should turn it into
  QuotaExhausted for that model, or ModelIncompatible so the router tries the
  paid variant.
- **Balance:** `GET /api/v1/key` is a cheap health and usage probe and could
  feed account health (`limit_remaining`, `usage_*`). `GET /api/v1/credits`
  needs a management key, which users should not be asked to paste.
- **Recommended FailureClass mapping:**

| Response | ProviderError | FailureClass |
|---|---|---|
| 401 | Auth | AccountUnavailable |
| 402 (default) | QuotaExhausted | AccountUnavailable |
| 402 with `limit_source: openrouter_in_flight_budget` | RateLimited (use Retry-After) | Transient (needs a native check) |
| 403 budget (`resets_at`) | QuotaExhausted | AccountUnavailable |
| 403 moderation or guardrail | InvalidRequest | Fatal (needs a native check; today it maps to Auth) |
| 408 | Timeout | Transient |
| 429 | RateLimited | Transient |
| 429 on `:free` with daily counter exhausted | QuotaExhausted | AccountUnavailable (or ModelIncompatible per model) |
| 400 with context-length text | ContextTooLong | ModelIncompatible |
| 404 | ModelNotFound | ModelIncompatible |
| 502 | Server | Transient |
| 503 (no provider meets routing) | Server | Transient; ModelIncompatible if it persists |
| 200 + `error` in body or stream | map `error.code` through `from_http` | per code |
