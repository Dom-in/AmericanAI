# OpenAI

## Summary

OpenAI Platform API (GPT and o-series models). AmericanAI already supports it
through the `OpenAiChat` protocol (`ProviderKind::OpenAi`, default base URL
`https://api.openai.com/v1`). The API is the reference that the
"OpenAI-compatible" ecosystem copies. OpenAI now recommends the Responses API
for new projects, but Chat Completions remains a documented endpoint.

A ChatGPT consumer subscription does not include API access; API usage is
billed separately on the OpenAI Platform.

Every fact below was checked 2026-12-18 against the linked page unless marked
"unconfirmed". The old `platform.openai.com/docs/...` URLs now 301-redirect to
`developers.openai.com/api/...`.

## Authentication

- HTTP Bearer: `Authorization: Bearer <OPENAI_API_KEY>`.
  Source: https://developers.openai.com/api/reference/overview (checked 2026-12-18)
- Optional `OpenAI-Organization` and `OpenAI-Project` headers select the
  organization/project the request is billed to (needed for users in several
  organizations or with legacy user keys). Same source.
- Admin API keys are a separate key type used only for Administration
  endpoints (including the Usage and Costs API below). Same source.
- Key format/prefix: commonly `sk-...` / `sk-proj-...`; **unconfirmed** (no
  official page checked states the format). Do not validate keys by prefix.
- OAuth: none for API use is documented on the pages checked. Never use
  ChatGPT session cookies or tokens.

## Base URL and endpoints

Base URL `https://api.openai.com/v1`
(source: https://developers.openai.com/api/reference/overview, checked 2026-12-18).

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` | https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create |
| Streaming | same endpoint with `"stream": true` (server-sent events); `stream_options.include_usage` adds a final usage chunk | same |
| Responses API (recommended for new projects) | `POST /v1/responses` (path **unconfirmed** in this research; the chat reference only links to it) | same |
| Models list | `GET /v1/models` | https://developers.openai.com/api/reference/resources/models/methods/list |
| Embeddings | `POST /v1/embeddings` (`model`, `input` required; optional `dimensions`, `encoding_format`) | https://developers.openai.com/api/reference/resources/embeddings/methods/create |
| Rerank | none found | unconfirmed (no rerank endpoint in the reference pages checked) |

## OpenAI compatibility

Full: this is the reference API. Note the streaming usage chunk is only sent
when `stream_options: {"include_usage": true}` is set, and it "may not arrive
if the stream is interrupted"
(https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create, checked 2026-12-18).

## Model discovery

`GET /v1/models` returns `data[]` objects with `id`, `object` ("model"),
`created` (Unix seconds), `owned_by`, and optional `shutdown_date`
(https://developers.openai.com/api/reference/resources/models/methods/list, checked 2026-12-18).

It does **not** return context window, pricing, modalities or tool support.
The list also includes non-chat models (embeddings, image, audio, moderation),
so AmericanAI must filter or let the owner mark capabilities with overrides.

## Capabilities

All from https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create (checked 2026-12-18) unless noted.

- Streaming: yes (SSE, `stream: true`).
- Tools: yes (`tools`, function and custom tools).
- Vision: yes for vision-capable models (image content parts); per-model
  support **unconfirmed** in this research.
- JSON / structured output: yes, `response_format` `json_schema`
  (Structured Outputs) and the older `json_object`.
- Reasoning: yes, `reasoning_effort` (values include none, minimal, low,
  medium, high, xhigh, max; support varies by model).
- Embeddings: yes (`/v1/embeddings`).
- Rerank: no dedicated endpoint found (unconfirmed).

## Pricing and free tier

- Official pricing: https://developers.openai.com/api/docs/pricing (checked
  2026-12-18). Prices are per 1M tokens (e.g. text-embedding-3-small $0.02).
  `omni-moderation-latest` is listed as free.
- The pricing page describes no general free tier or trial for model usage.
  It links to a check on whether ChatGPT subscribers "can claim API credits";
  eligibility and amounts are **unconfirmed**.
- Usage tiers (https://developers.openai.com/api/docs/guides/rate-limits,
  checked 2026-12-18): a "Free" tier exists for users "in an allowed
  geography" with a $100 monthly usage limit; Build ($5 credit purchases,
  $500/month), Launch ($100, $5,000/month), Grow ($500, $200,000/month).
  Tiers upgrade automatically with total credit purchases. Which models and
  how much a Free-tier account can actually call without buying credits is
  **unconfirmed**; treat it as a prepaid-credit API.

## Rate limits and usage info

Rate-limit response headers (https://developers.openai.com/api/docs/guides/rate-limits, checked 2026-12-18; "may be absent from a given response"):
`Retry-After`, `x-ratelimit-limit-requests`, `x-ratelimit-limit-tokens`,
`x-ratelimit-remaining-requests`, `x-ratelimit-remaining-tokens`,
`x-ratelimit-reset-requests`, `x-ratelimit-reset-tokens`,
`x-ratelimit-limit-project-tokens`, `x-ratelimit-remaining-project-tokens`,
`x-ratelimit-reset-project-tokens`.

Other response headers: `x-request-id`, `openai-processing-ms`
(https://developers.openai.com/api/reference/overview, checked 2026-12-18).

Usage / balance API: the Usage API (`/v1/organization/usage/...`) and Costs
API (`/v1/organization/costs`) require an **Admin key**, not a normal project
key (https://developers.openai.com/api/reference/resources/admin/subresources/organization/subresources/usage/methods/costs, checked 2026-12-18).
No endpoint returning the remaining prepaid credit balance was found
(unconfirmed).

Errors (https://developers.openai.com/api/docs/guides/error-codes, checked 2026-12-18):

| Situation | Status | `error.code` / text |
|---|---|---|
| Rate limit | 429 | rate limit ("You are sending requests too quickly"), `rate_limit_exceeded`, `slow_down` |
| Credit exhausted | 429 | `credit_balance_exhausted` |
| Spend limit | 429 | `project_spend_limit_exceeded`, `organization_spend_limit_exceeded`, `api_key_spend_limit_exceeded` |
| OpenAI-assigned usage limit | 429 | `organization_usage_limit_exceeded` |
| Billing in general | 429 | `error.type` may be `insufficient_quota`; "check `error.code` even when the status is `429`" |
| Auth | 401 | invalid authentication, incorrect key, no organization, IP not allowlisted |
| Region | 403 | unsupported country, region, or territory |
| Not found | 404 | resource not found |
| Server error | 500 | "Issue on our servers" |
| Overloaded | 503 | `server_is_overloaded` |

## Status page

https://status.openai.com (incident.io-hosted; has an "APIs" group with Chat
Completions, Responses, Embeddings, etc.; no RSS/JSON feed link visible on the
page) (checked 2026-12-18).

## SDK

Official (https://developers.openai.com/api/docs/libraries, checked 2026-12-18):
Python `openai`, TypeScript/JavaScript `openai`, .NET `OpenAI`, Java
`com.openai:openai-java`, Go `github.com/openai/openai-go/v3`, Ruby `openai`.
No official Rust SDK; AmericanAI uses raw HTTP, which is fine.

## Integration notes for AmericanAI

- Reuse `openai_compat`: yes, it is the reference. No native adapter needed
  for chat. A Responses API adapter is optional future work (newer features,
  reasoning items), not required.
- Always send `stream_options: {"include_usage": true}` when streaming, or
  token counts will be missing.
- Discovery: `/v1/models` lists non-chat models and has no capability or
  price fields. Filter by id heuristics only as a hint; rely on overrides.
- Read `x-ratelimit-*` and `Retry-After` into `RateLimited { retry_after }`.
- Recommended FailureClass mapping:
  - 429 with `error.code` `rate_limit_exceeded` / `slow_down` (or no billing
    code) -> `RateLimited` -> **Transient**.
  - 429 with `credit_balance_exhausted`, `*_spend_limit_exceeded`,
    `organization_usage_limit_exceeded`, or `type: insufficient_quota` ->
    `QuotaExhausted` -> **AccountUnavailable**. The current `from_http`
    keyword match catches `insufficient_quota`/`quota`/`credit`; it would
    **miss** `project_spend_limit_exceeded` / `api_key_spend_limit_exceeded`
    if the body carries no `type: insufficient_quota`. Match on `error.code`
    containing `spend_limit` or `usage_limit` too.
  - 401 -> `Auth` -> **AccountUnavailable**. 403 (unsupported region) ->
    **AccountUnavailable**.
  - 404 -> `ModelNotFound` -> **ModelIncompatible**.
  - 500 / 503 `server_is_overloaded` -> `Server` -> **Transient**.
  - 400 context length -> **ModelIncompatible**; other 400 -> **Fatal**.
