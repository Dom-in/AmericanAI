# Mistral AI

## Summary

Mistral AI's API (La Plateforme / Mistral Studio), at `https://api.mistral.ai/v1`.
AmericanAI supports it as `ProviderKind::Mistral` through `openai_compat`. The
request and response shapes follow OpenAI Chat Completions closely, with
Mistral-specific extras; Mistral does not itself publish an "OpenAI
compatibility" guarantee on the pages checked. Its models list is rich
(capability flags, context length). **The free mode has no API usage**: keys
can be created, but requests fail with 402 until pay-as-you-go is enabled.
**Pro and Team plans include a monthly API allowance** for "your own
applications and third-party tools", so an owner on Pro or Team can use an API
key in AmericanAI without pay-as-you-go (see Pricing below).

Every fact below was checked 2026-12-18 against the linked page unless marked
"unconfirmed".

## Authentication

- `Authorization: Bearer <key>`
  (https://docs.mistral.ai/api/endpoint/models and
  https://docs.mistral.ai/resources/error-glossary, checked 2026-12-18).
- Key format: not documented (unconfirmed).
- OAuth for API use: none found. The Mistral Vibe app (formerly Le Chat) login
  is not an API key. A Pro or Team plan's API allowance is used through an API
  key. Which key type draws on that allowance (a Studio key or the Vibe "plan
  key") is not stated on the pages checked (unconfirmed). Driving the Vibe CLI
  signed in with a browser session from AmericanAI: **Unclear (ask vendor)**
  (see [MUST_SUPPORT.md](../MUST_SUPPORT.md#mistral)).

## Base URL and endpoints

Base URL `https://api.mistral.ai/v1` (https://docs.mistral.ai/api/endpoint/models,
checked 2026-12-18). Endpoint index: https://docs.mistral.ai/api/ (checked
2026-12-18).

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` | https://docs.mistral.ai/api/endpoint/chat |
| Streaming | `stream: true` (SSE); `stream_options.include_usage` "must be explicitly set to receive token usage in stream events" | https://docs.mistral.ai/resources/known-limitations |
| FIM (code) | POST Fim Completion (path not captured; unconfirmed) | https://docs.mistral.ai/api/ |
| Models list | `GET /v1/models` (optional `provider`, `model` query) | https://docs.mistral.ai/api/endpoint/models |
| Embeddings | POST Embeddings (`/v1/embeddings`, path unconfirmed) | https://docs.mistral.ai/api/ |
| Moderation / classification / OCR | listed in the API index | https://docs.mistral.ai/api/ |
| Rerank | none listed (unconfirmed) | - |

## OpenAI compatibility

Partial (close). From https://docs.mistral.ai/api/endpoint/chat and
https://docs.mistral.ai/resources/known-limitations (checked 2026-12-18):

- `tool_choice`: `auto`, `none`, `any`, `required`, or a named function.
  `any` "forces a tool call but doesn't guarantee which tool is selected".
- `response_format`: `text`, `json_object`, `json_schema`. With `json_object`
  the prompt must also mention JSON or the model "may stream unbounded
  whitespace".
- Reasoning: `reasoning_effort` (`none` ... `max`) and `prompt_mode:
  "reasoning"`.
- Extras not in OpenAI: `safe_prompt`, `random_seed`, `top_k`,
  `repetition_penalty`, `min_tokens`, `guardrails`, `prompt_cache_key`,
  `service_tier` values (`auto`, `priority`, `fast`, `standard_only`), etc.
- Stream usage needs `stream_options.include_usage`.
- Error bodies differ: `{object:"error", message, type, param, code (4-digit
  string), raw_status_code}`; 401 is `{"detail": "Invalid API Key"}`; 422 is a
  `detail` list (https://docs.mistral.ai/resources/error-glossary).

## Model discovery

`GET /v1/models` (https://docs.mistral.ai/api/endpoint/models, checked
2026-12-18) returns per model: `id`, `name`, `description`, `created`,
`owned_by`, `type` (`base` / `fine-tuned`), `aliases`, `released_at`,
`deprecation`, `deprecation_replacement_model`, **`max_context_length`**
(schema default 32768, so treat as unreliable if exactly that),
`default_model_temperature`, `billing_model_name`, and a **`capabilities`**
object of booleans: `completion_chat`, `completion_fim`, **`function_calling`**,
**`vision`**, **`reasoning`**, `embedding`, `classification`, `moderation`,
`ocr`, `fine_tuning`, audio flags, and more. No pricing, no max-output field.

## Capabilities

- Streaming: yes.
- Tools: yes, per `capabilities.function_calling`.
- Vision: per `capabilities.vision`.
- JSON / structured output: `json_object` and `json_schema`.
- Reasoning: per `capabilities.reasoning`; `reasoning_effort`.
- Embeddings: yes (`capabilities.embedding`; embeddings endpoint).
- Rerank: none found (unconfirmed).
- Also FIM, OCR, moderation, classification, audio.

## Pricing and free tier

- Pricing: https://mistral.ai/pricing links to the per-model table at
  https://docs.mistral.ai/inference/pricing (the table itself not fetched;
  checked 2026-12-18). Batch is 50% cheaper; cached input up to 90% cheaper.
- Free tier: **no free API usage**. "Free mode includes a monthly allowance
  for trying Vibe and Studio but no API usage. You can create API keys, but
  model requests fail with HTTP 402 (code 2314) until you enable pay-as-you-go
  with prepaid credits or move to Pro or Team"
  (https://docs.mistral.ai/deployment/laplateforme/tier/, checked 2026-12-18).
  Plans listed: Free mode, Pay-as-you-go, Pro, Team, Enterprise.
- Pro and Team include API usage: "Pro and Team plans include both Vibe usage
  and API usage, as two separate monthly allowances." "Free mode includes only
  Vibe usage." Usage from non-Mistral tools "counts toward the API monthly
  usage" (https://docs.mistral.ai/admin/billing-usage/subscriptions, checked
  2026-12-18). "The API allowance covers API usage, such as calls from your own
  applications and third-party tools"
  (https://docs.mistral.ai/vibe/code/cli/api-keys-profiles, checked 2026-12-18).
  Free mode keys still fail with 402 code 2314
  (https://docs.mistral.ai/admin/billing-usage/usage-limits, checked 2026-12-18).
- Plan prices: Pro $14.99/month, Team $24.99/user/month, excluding tax;
  "Subject to fair usage limits and Mistral's Terms of Service"
  (https://mistral.ai/pricing/, checked 2026-12-18). These are paid plans.

## Rate limits and usage info

- Limits at Organization level, per model: tokens per minute, requests per
  second, tokens per month; workspace spending limits exist
  (https://docs.mistral.ai/deployment/laplateforme/tier/, checked 2026-12-18).
  Viewed in the admin panel (`admin.mistral.ai/plateforme/limits`, usage at
  `admin.mistral.ai/organization/usage`).
- Headers: `Retry-After`, `x-ratelimit-limit-*`, `x-ratelimit-remaining-*`
  (e.g. `x-ratelimit-limit-req-minute`)
  (https://docs.mistral.ai/resources/error-glossary, checked 2026-12-18).
- Usage / balance API: none found (unconfirmed); usage is in the admin panel.

Errors (https://docs.mistral.ai/resources/error-glossary, checked 2026-12-18):

| Situation | Status | `code` |
|---|---|---|
| Rate limit | 429 | `1300` "Rate limit exceeded" |
| Free mode, no chat quota | 429 | `1300` with `x-ratelimit-limit-req-minute: 0` (retrying never helps) |
| Out of capacity | 429 | `3505`, `3801` ("Not enough capacity available...") |
| Need a subscription (free mode) | 402 | `2314` |
| Out of credits | 402 | `2308`, type `billing_wallet_depleted` |
| Monthly spending cap | 402 | `2300` |
| Context too long | 400 | `3059` "Prompt <N> > <M> maximum context length" |
| Bad / expired key | 401 | (no code; `{"detail":"Invalid API Key"}`) |
| Permission | 403 | - |
| Not found | 404 | - |
| Validation | 422 | `detail` list |
| Server | 500, 502, 503, 504 | retry after a delay |

## Status page

Unconfirmed. `https://status.mistral.ai` returned 403 to the fetcher (checked
2026-12-18).

## SDK

Python `mistralai`, TypeScript `@mistralai/mistralai`
(https://docs.mistral.ai/getting-started/clients/, checked 2026-12-18). No
statement on OpenAI SDK compatibility there.

## Integration notes for AmericanAI

- Reuse `openai_compat`: yes for chat. Send `stream_options.include_usage`.
- Map discovery: `max_context_length` -> context window (ignore if exactly
  32768 and unknown model?), `capabilities.function_calling` -> tools,
  `vision`, `reasoning`; skip models where `completion_chat` is false
  (embedding, OCR, moderation models). Use `deprecation` to flag models.
- Show a clear message when a new key gets 402 `2314`: "Mistral's free mode
  has no API access; enable pay-as-you-go or use a Pro or Team plan, which
  include API usage".
- Recommended FailureClass mapping:
  - 429 `1300` -> `RateLimited` -> **Transient**, **except** when
    `x-ratelimit-limit-req-minute` (or any `x-ratelimit-limit-*`) is `0` ->
    `QuotaExhausted` -> **AccountUnavailable**. The current classifier would
    retry this forever as Transient.
  - 429 `3505` / `3801` (capacity) -> **Transient**; another model may help,
    so ModelIncompatible is also defensible.
  - 402 (`2314`, `2308`, `2300`) -> `QuotaExhausted` -> **AccountUnavailable**
    (already handled by status).
  - 400 `3059` -> `ContextTooLong` -> **ModelIncompatible** (the existing
    "maximum context" keyword catches it).
  - 401, 403 -> **AccountUnavailable**; 404 -> **ModelIncompatible**;
    422 -> **Fatal**; 5xx -> **Transient**.
