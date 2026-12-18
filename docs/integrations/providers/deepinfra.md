# DeepInfra

## Summary

DeepInfra hosts many open-weight models (chat, embeddings, rerank, image, speech) behind an OpenAI-compatible API. It is **not** in `ProviderKind` today. Its OpenAI-format model list includes context length, pricing and capability tags under `metadata`. It is the only provider in this group with a documented **balance and billing-status API** (`/payment/checklist`). Concurrency limits apply per model.

Every fact below was checked on 2026-12-18 against the URL given next to it.

## Authentication

- Bearer token: `Authorization: Bearer $DEEPINFRA_API_KEY`. `x-api-key` and `xi-api-key` headers are also accepted. Source: https://docs.deepinfra.com/account/authentication.md, https://docs.deepinfra.com/api-reference/models/openai-models.md (checked 2026-12-18)
- Keys have scopes. New keys get `inference`, `models:read`, `account:read` and `voice:read`. Billing endpoints need `billing:read`, which is not a default scope. A request outside a key's scopes returns 403 naming the missing scope. Source: https://docs.deepinfra.com/account/authentication.md, https://docs.deepinfra.com/api-reference/billing/usage.md (checked 2026-12-18)
- Raw key format: unconfirmed. Scoped JWTs start with `jwt:`.

## Base URL and endpoints

- OpenAI base URL: `https://api.deepinfra.com/v1/openai`. Source: https://docs.deepinfra.com/chat/overview (checked 2026-12-18)
- The API reference also documents `https://api.deepinfra.com/v1/chat/completions` and `/v1/models`. Source: https://docs.deepinfra.com/api-reference/chat-completions/openai-chat-completions.md (checked 2026-12-18)

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/openai/chat/completions` (base URL above) or `POST /v1/chat/completions` | https://docs.deepinfra.com/chat/overview, https://docs.deepinfra.com/api-reference/chat-completions/openai-chat-completions.md |
| Streaming | the same endpoint with `stream: true`; `stream_options.include_usage` defaults to `true` | https://docs.deepinfra.com/api-reference/chat-completions/openai-chat-completions.md |
| Models list (OpenAI format) | `GET /v1/models`. The schema text also mentions `/v1/openai/models`; which is canonical is unconfirmed | https://docs.deepinfra.com/api-reference/models/openai-models.md |
| Models list (native) | `GET https://api.deepinfra.com/models/list` | https://docs.deepinfra.com/api-reference/models/models-list.md |
| Embeddings | `POST https://api.deepinfra.com/v1/embeddings` | https://docs.deepinfra.com/api-reference/embeddings/openai-embeddings.md |
| Rerank | `POST https://api.deepinfra.com/v1/inference/{model_name}` with `queries` and `documents`; returns `scores` | https://docs.deepinfra.com/apis/reranker.md |

## OpenAI compatibility

Partial. The docs say: "We may not be 100% compatible with all OpenAI parameters". No list of unsupported parameters is given. Source: https://docs.deepinfra.com/chat/overview (checked 2026-12-18)

- `n` ranges from 1 to 4. Most models cap output at 16,384 tokens. Source: https://docs.deepinfra.com/api-reference/chat-completions/openai-chat-completions.md, https://docs.deepinfra.com/chat/overview (checked 2026-12-18)
- Extras:
  - `service_tier` (`priority` costs 50% more; `flex` is 20% cheaper).
  - `fail_fast`: returns 429 `engine_overloaded` instead of queueing.
  - `models`: up to 4 fallback models.
  - `response_format` type `regex`.
  - `reasoning_effort` up to `max`.
  - `thinking` object.
  - Source: https://docs.deepinfra.com/chat/overview, https://docs.deepinfra.com/api-reference/chat-completions/openai-chat-completions.md (checked 2026-12-18)
- The response schema, including usage fields, is not documented on the reference page (unconfirmed).

## Model discovery

- `GET /v1/models` returns `{object:"list", data:[...]}`. Source: https://docs.deepinfra.com/api-reference/models/openai-models.md (checked 2026-12-18)
  - Each item has `id`, `owned_by` and an optional `metadata` object.
  - `metadata` contains `context_length`, `max_tokens`, `pricing` and `tags`.
  - For chat models, `pricing` has `input_tokens`, `output_tokens` and `cache_read_tokens`. Units are unconfirmed (the native list uses cents).
  - `tags` always includes the surface (for example `chat`) and may include `vision`, `reasoning`, `reasoning_effort` and `prompt_cache`.
  - Without the `models:read` scope the caller is treated as anonymous.
- `GET /models/list` (native, no auth in its spec) returns `model_name`, `type`, `reported_type`, `max_tokens` (context size), `tags` and `pricing`. Pricing is a union of types, for example `tokens` with `cents_per_input_token` and `cents_per_output_token`. Source: https://docs.deepinfra.com/api-reference/models/models-list.md (checked 2026-12-18)

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes | https://docs.deepinfra.com/api-reference/chat-completions/openai-chat-completions.md |
| Tools | yes: function tools; `tool_choice` `none`, `auto`, `required`, a named function, or `allowed_tools` | same |
| Vision | per model (`vision` tag) | https://docs.deepinfra.com/api-reference/models/openai-models.md |
| JSON / structured output | yes: `json_object`, `json_schema`, `regex` | https://docs.deepinfra.com/api-reference/chat-completions/openai-chat-completions.md |
| Reasoning | yes: `reasoning_effort`, `reasoning` and `thinking` objects | same |
| Embeddings | yes | https://docs.deepinfra.com/api-reference/embeddings/openai-embeddings.md |
| Rerank | yes, through the native inference endpoint (not an OpenAI shape) | https://docs.deepinfra.com/apis/reranker.md |

## Pricing and free tier

- Pricing page: https://deepinfra.com/pricing (checked 2026-12-18). It describes pay-as-you-go, prepaid and invoiced billing, plus an optional spending limit. Per-model prices also come back from the models APIs.
- Free tier: none documented on the pricing page. Programme credits exist, for example DeepStart for qualifying startups (credits expire 1 year after approval). Source: https://deepinfra.com/pricing, https://deepinfra.com/deepstart (checked 2026-12-18)

## Rate limits and usage info

- Limits are **concurrent requests**: 200 per public model by default, and you can request more in the dashboard. Source: https://docs.deepinfra.com/account/rate-limits (checked 2026-12-18)
- Rate-limit response headers: unconfirmed; none are documented.
- Usage API: `GET https://api.deepinfra.com/payment/usage?from=YYYY.MM[&to=...]`. It returns months, items and `total_cost` in cents, and needs `billing:read`. Source: https://docs.deepinfra.com/api-reference/billing/usage.md (checked 2026-12-18)
- Balance and status API: `GET https://api.deepinfra.com/payment/checklist`, which needs `billing:read`. Source: https://docs.deepinfra.com/api-reference/billing/get-checklist.md (checked 2026-12-18)
  - `stripe_balance`: a negative value means funds ready to spend.
  - `suspended` and `suspend_reason`: `balance`, `payment-method`, `overdue-invoices`, `limit-reached`, `admin`, `bad-cc` or `missing-address`.
  - `limit`, `recent`, and `scoped_credits[].remaining_cents`.
- Error codes:
  - Rate limit: **429** ("Rate limited"). Also 429 "Model busy" on overloaded dedicated endpoints, occasional 429s under high load, and 429 `engine_overloaded` with `fail_fast`. Source: https://docs.deepinfra.com/account/rate-limits, https://docs.deepinfra.com/chat/overview (checked 2026-12-18)
  - Quota: **402** ("a `402`/quota error means the account needs funding"). Source: https://docs.deepinfra.com/integrations/pi (checked 2026-12-18)
  - Auth: **401** (wrong key) and **403** (missing scope). Source: https://docs.deepinfra.com/integrations/pi, https://docs.deepinfra.com/account/authentication.md (checked 2026-12-18)
  - Validation: **422**. Deprecated model with `no_replacement`: **404** `model_deprecated`. Source: https://docs.deepinfra.com/api-reference/chat-completions/openai-chat-completions.md (checked 2026-12-18)
  - Outage codes: unconfirmed (no error reference page exists).

## Status page

https://status.deepinfra.com ("DeepInfra Status": API, website and per-model components). Checked 2026-12-18.

## SDK

No DeepInfra-branded SDK is documented. The docs use the OpenAI SDKs with the base URL above, and integration guides cover the Vercel AI SDK and LangChain. Source: https://docs.deepinfra.com/chat/overview, https://docs.deepinfra.com/llms.txt (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** reuse `openai_compat`. Add `ProviderKind::DeepInfra` with base URL `https://api.deepinfra.com/v1/openai`. Verify that `{base}/models` resolves; otherwise point discovery at `https://api.deepinfra.com/v1/models`.
- **Parser:** extend it to read `metadata.context_length`, `metadata.max_tokens`, `metadata.tags` (for `vision` and `reasoning`) and `metadata.pricing.input_tokens`/`output_tokens`. Confirm the units first: the native list uses cents, the OpenAI list is unconfirmed.
- **Balance check (optional):** call `/payment/checklist` when the key has `billing:read`, to show balance and suspension reason. Fall back silently on 403.
- **FailureClass mapping:**
  - 402 → QuotaExhausted → AccountUnavailable.
  - 401/403 → Auth → AccountUnavailable.
  - 429 → RateLimited → Transient.
  - 404 `model_deprecated` → ModelNotFound.
  - 422 → InvalidRequest → Fatal.
  - 5xx → Server → Transient.
