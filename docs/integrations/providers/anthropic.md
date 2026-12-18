# Anthropic

## Summary

Claude API (Messages API). AmericanAI already has a native adapter for it
(`Protocol::AnthropicMessages`, `crates/aai-gateway/src/providers/anthropic.rs`,
default base URL `https://api.anthropic.com`). Anthropic also offers an
OpenAI SDK compatibility layer, but documents it as intended for testing, not
production.

A Claude.ai consumer subscription (Pro, Max, etc.) is not an API key. API usage
uses a Developer API key from the Claude Console and prepaid credits. Some
paid Claude plans include monthly API credits that are claimed in the Console
(see Pricing); that is still API-key access, not subscription login.

Every fact below was checked 2026-12-18 against the linked page unless marked
"unconfirmed". The old `docs.claude.com/en/api/...` URLs now 301-redirect to
`platform.claude.com/docs/en/api/...`.

## Authentication

Source: https://platform.claude.com/docs/en/manage-claude/api-keys (checked 2026-12-18)

- A Developer API key is sent as `Authorization: Bearer <key>`, or in the
  legacy `x-api-key: <key>` header. "Send only one."
- Every request must carry `anthropic-version` (current latest
  `2026-10-21`; `2023-06-01` is still listed). Source:
  https://platform.claude.com/docs/en/api/versioning (checked 2026-12-18).
- Keys scoped to the **organization** (rather than one workspace) must send
  `anthropic-workspace-id: wrkspc_...` on every request, otherwise 400
  `invalid_request_error` ("This API key is not scoped to a workspace...").
- Key format: the docs' sample shows `sk-ant-...`; Admin keys are
  `sk-ant-admin01-...`
  (https://platform.claude.com/docs/en/manage-claude/usage-cost-api, checked 2026-12-18).
  An Admin key cannot call Claude.
- Keys can have an expiration (3h, 1d, 7d, 30d, custom, or never); an expired
  key returns 401 `authentication_error`.
- Other official credentials exist (CLI sign-in via `ant auth login`,
  Workload Identity Federation, App Attest for iOS/macOS) giving short-lived
  access tokens (https://platform.claude.com/docs/en/manage-claude/authentication,
  checked 2026-12-18). These are for the developer's own workspace; none is a
  documented way for a third-party desktop app to use a consumer
  subscription. AmericanAI should keep to Developer API keys. Never use
  claude.ai cookies or tokens.

## Base URL and endpoints

Base URL `https://api.anthropic.com`.

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/messages` | https://platform.claude.com/docs/en/manage-claude/api-keys (request example) |
| Streaming | same, `"stream": true`; named SSE events (format since `2023-06-01`); errors can arrive mid-stream as `error` events after a 200 | https://platform.claude.com/docs/en/api/versioning ; https://platform.claude.com/docs/en/api/errors |
| Models list | `GET /v1/models` (`limit` 1..1000, default 20; cursor `after_id` / `before_id`; `lifecycle[]` filter) | https://platform.claude.com/docs/en/api/models-list |
| OpenAI-compatible chat | `POST https://api.anthropic.com/v1/chat/completions` | https://platform.claude.com/docs/en/api/openai-sdk |
| Embeddings | none first-party found (unconfirmed) | - |
| Rerank | none found (unconfirmed) | - |

Request size limit: Messages API 128 MB; over it, 413 `request_too_large`
(https://platform.claude.com/docs/en/api/errors, checked 2026-12-18).

## OpenAI compatibility

Partial. Source: https://platform.claude.com/docs/en/api/openai-sdk (redirects
to `/docs/en/cli-sdks-libraries/libraries/openai-sdk`, checked 2026-12-18).

- Base URL `https://api.anthropic.com/v1/`; Chat Completions only. The
  Responses API is not supported.
- "Primarily intended to test and compare model capabilities, and is not
  considered a long-term or production-ready solution for most use cases."
- `strict` on tools is ignored; `response_format` accepts only `json_schema`
  with `strict: true` (`json_object` / `text` return 400).
- `reasoning_effort` ignored; thinking is not returned in responses;
  `thinking: {"type":"adaptive"}` returns 400.
- Some newer models return 400 for forced `tool_choice` (`"required"` or a
  named function).
- Audio and file content parts return 400; prompt caching is not supported;
  `n` must be 1; system/developer messages are hoisted and concatenated.
- `temperature` below 1 or `top_p` other than 0.99 return 400 on Claude 4.7+
  models.
- `usage.*_details` are always empty. Rate-limit headers: `x-ratelimit-limit-*`
  are not returned (limits are in `x-ratelimit-requests` /
  `x-ratelimit-tokens`); `x-ratelimit-remaining-*`, `x-ratelimit-reset-*`,
  `retry-after`, `x-request-id` are supported.
- Error format matches OpenAI's shape, but messages are not equivalent.

## Model discovery

Yes, `GET /v1/models`
(https://platform.claude.com/docs/en/api/models-list, checked 2026-12-18). Each
`ModelInfo` returns:

- `id`, `type` ("model"), `display_name`, `created_at`, `line`
  (haiku/sonnet/opus/fable/mythos or null).
- `lifecycle` (`active` / `deprecated` / `retired`), `deprecated_at`,
  `retires_at`. By default only active and deprecated models are listed.
- **Context window:** `max_input_tokens`; **max output:** `max_tokens`.
- **Capabilities** object: `image_input`, `pdf_input`, `structured_outputs`,
  `thinking` (with `types`: adaptive / enabled / disabled / between_tools),
  `effort` (low/medium/high/xhigh/max), `batch`, `citations`,
  `code_execution`, `server_tools` (web_search, code_execution),
  `context_management`, `async_tools`.
- **Not returned:** pricing. Tool-calling support is not a separate flag
  (all listed Claude chat models support client tools; unconfirmed as a
  per-model guarantee).
- Pagination: `has_more`, `first_id`, `last_id`. The current adapter asks for
  `limit=1000` in one call, which is the documented maximum.

## Capabilities

- Streaming: yes (SSE).
- Tools: yes (client tools; plus server tools such as web search and code
  execution, billed separately; https://platform.claude.com/docs/en/about-claude/pricing,
  checked 2026-12-18).
- Vision: yes where `capabilities.image_input.supported`; PDF input where
  `pdf_input.supported`.
- JSON / structured output: yes where `structured_outputs.supported`.
- Reasoning: extended / adaptive thinking and `effort`, per model
  capabilities.
- Embeddings: no first-party endpoint found (unconfirmed).
- Rerank: none found (unconfirmed).
- Sampling parameters: "`temperature`, `top_p`, and `top_k` ... are not
  supported on Claude 4.7 and later models and Claude Mythos Preview, or on any
  model starting with API version `2026-10-21`. Setting them to a non-default
  value returns a 400 error"
  (https://platform.claude.com/docs/en/build-with-claude/working-with-messages,
  checked 2026-12-18).

## Pricing and free tier

- Official pricing: https://platform.claude.com/docs/en/about-claude/pricing
  (checked 2026-12-18), which also points to https://claude.com/pricing as
  the most current source. Prices are per million tokens (MTok), with
  separate cache-write, cache-hit, batch (50% off), fast-mode and
  data-residency (1.1x for `inference_geo: "us"`) rates.
- Free tier: "The Claude API has no free tier or self-serve trial, and new
  accounts don't include free credits." Minimum credit purchase is $5 USD.
  Claude Max, Ultra and Team plans include monthly API credits that can be
  claimed in the Console; enterprise trials via sales. (Same page.)

## Rate limits and usage info

Source: https://platform.claude.com/docs/en/api/rate-limits (checked 2026-12-18)

- Limits per model class: RPM, ITPM (only uncached input counts), OTPM; token
  bucket algorithm; also "ramp limits" on sharp usage increases.
- Tiers: Start ($500/month spend cap), Build ($1,000), Scale ($200,000),
  Custom (none). New organizations may start in a lower "Evaluation" tier.
- Response headers: `retry-after`,
  `anthropic-ratelimit-requests-{limit,remaining,reset}`,
  `anthropic-ratelimit-tokens-{limit,remaining,reset}`,
  `anthropic-ratelimit-input-tokens-{limit,remaining,reset}`,
  `anthropic-ratelimit-output-tokens-{limit,remaining,reset}`, and
  `anthropic-priority-*` (Priority Tier only). Reset values are RFC 3339.
- Every response has a `request-id` header; error bodies carry `request_id`
  (https://platform.claude.com/docs/en/api/errors, checked 2026-12-18).
- Usage / balance API: the Usage and Cost API
  (`/v1/organizations/usage_report/messages`, `/v1/organizations/cost_report`,
  now "legacy"; successor Usage and Cost Analytics API in beta) needs an
  **Admin API key** or an organization-scoped personal/service key; "an
  individual Claude Console account can't create an Admin API key"
  (https://platform.claude.com/docs/en/manage-claude/usage-cost-api, checked
  2026-12-18). No credit-balance endpoint found (unconfirmed).

Errors (https://platform.claude.com/docs/en/api/errors and the rate-limits
page, checked 2026-12-18). Body: `{"type":"error","error":{"type":...,"message":...,"details":{"error_code":...}},"request_id":...}`.

| Situation | Status / type / code |
|---|---|
| Rate limit | 429 `rate_limit_error`, usually with `retry-after` |
| Ramp limit | 429 `rate_limit_error`, `details.error_code: ramp_limit_exceeded`, with `retry-after` |
| Tier monthly spend cap reached | 429 `rate_limit_error`, `details.error_code: enforced_spend_limit_reached`, **no** `retry-after`; fails until 00:00 UTC on the 1st of next month |
| Spend limit the owner set | **400** `invalid_request_error`, message starts "You have reached your specified API usage limits" (or "...specified workspace API usage limits") |
| Credit balance too low | message wording **unconfirmed** in this research (the existing classifier matches "credit balance") |
| Billing / payment problem | 402 `billing_error` |
| Auth | 401 `authentication_error` (bad, revoked or expired key) |
| Permission | 403 `permission_error` |
| Not found | 404 `not_found_error` |
| Request too large | 413 `request_too_large` |
| Internal error | 500 `api_error` (respect `x-should-retry: false`) |
| Timeout | 504 `timeout_error` (also sometimes on 500) |
| Overloaded | 529 `overloaded_error` |

## Status page

https://status.claude.com (components include "Claude API (api.anthropic.com)"
and "Claude Console"; feeds https://status.claude.com/history.atom and
https://status.claude.com/history.rss) (checked 2026-12-18).

## SDK

Official SDKs shown in the docs' samples
(https://platform.claude.com/docs/en/manage-claude/api-keys, checked
2026-12-18): Python, TypeScript, C#, Go (`github.com/anthropics/anthropic-sdk-go/v2`),
Java, PHP, Ruby, **Rust**; plus the `ant` CLI. Exact Rust crate name
unconfirmed. AmericanAI's own HTTP adapter remains fine.

## Integration notes for AmericanAI

- Keep the native adapter. Do not route Anthropic through `openai_compat`:
  the compatibility layer is documented as non-production, drops thinking,
  caching, PDF/file input and strict schemas.
- The adapter sends `anthropic-version: 2023-06-01` and `x-api-key`; both are
  still documented. Moving to `2026-10-21` makes `temperature`/`top_p`/`top_k`
  a 400 on every model.
- **Bug risk:** the adapter forwards `req.temperature`. On Claude 4.7+ any
  non-default temperature returns 400 even on `2023-06-01`. Omit temperature
  for those models (use the model's capabilities or an override flag), or
  classify this 400 as `Unsupported` -> ModelIncompatible rather than Fatal.
- Support organization-scoped keys: add an optional per-account
  `anthropic-workspace-id` header.
- Discovery is rich: map `max_input_tokens` -> context window, `max_tokens`
  -> max output, `image_input` -> vision, `structured_outputs` -> JSON,
  `thinking.supported` -> reasoning. Skip `lifecycle: retired`; flag
  `deprecated`. No prices; owner overrides remain needed.
- Recommended FailureClass mapping (prefer `error.type` and
  `error.details.error_code` over keyword search):
  - 429 `rate_limit_error` with no `error_code` or `ramp_limit_exceeded` ->
    `RateLimited` (use `retry-after`) -> **Transient**.
  - 429 with `enforced_spend_limit_reached` -> `QuotaExhausted` ->
    **AccountUnavailable**. The current `from_http` keyword check (`quota`,
    `credit`, `billing`) does **not** match this body ("usage limits"), so it
    is wrongly treated as a transient rate limit. Fix by matching
    `enforced_spend_limit_reached`.
  - 400 with "You have reached your specified" ... "usage limits" ->
    `QuotaExhausted` -> **AccountUnavailable** (currently falls through to
    `InvalidRequest`/Fatal).
  - 402 `billing_error` -> **AccountUnavailable** (already handled).
  - 401, 403 -> `Auth` -> **AccountUnavailable**.
  - 404 -> **ModelIncompatible**; 413 -> `ContextTooLong` -> **ModelIncompatible**.
  - 500, 504 -> **Transient** (unless `x-should-retry: false`); 529
    `overloaded_error` -> **Transient** (already handled).
