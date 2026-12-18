# xAI Grok

## Summary

xAI's Grok API. AmericanAI supports it as `ProviderKind::Xai` through the
OpenAI-compatible adapter, default base URL `https://api.x.ai/v1`. xAI's
current documentation (now at `docs.grok.com`; `docs.x.ai` 301-redirects there)
shows the inference host as **`https://api.grok.com`**, and calls Chat
Completions the "stateless, OpenAI-compatible predecessor" of its Responses
API. xAI has a separate Management API with a prepaid-balance endpoint.

A Grok / X Premium consumer subscription is not an API key.

Every fact below was checked 2026-12-18 against the linked page unless marked
"unconfirmed". Some xAI pages name the company differently ("SpaceXAI",
"SpaceXSI"); this does not change the API.

## Authentication

- Inference: `Authorization: Bearer <XAI_API_KEY>`
  (https://docs.grok.com/developers/rest-api-reference/inference/models and
  https://docs.grok.com/docs/key-information/debugging, checked 2026-12-18).
- Management API (billing, keys): a separate **Management API key**, also
  Bearer, against `https://management-api.x.ai`
  (https://docs.grok.com/developers/rest-api-reference/management/billing,
  checked 2026-12-18).
- Keys are created in the Grok Console (`console.x.ai`). Key format/prefix not
  documented on the pages checked (unconfirmed).
- OAuth for API use: none found.

## Base URL and endpoints

Inference host: `https://api.grok.com` with `/v1` paths, per
https://docs.grok.com/developers/rest-api-reference/inference and the
quickstart https://docs.grok.com/overview (checked 2026-12-18). The
`https://api.x.ai/v1` host that AmericanAI uses is not on those pages; a web
search summary said other official xAI pages still use `api.x.ai`, but this
could not be confirmed directly (x.ai/api returned 403). **Whether
`api.x.ai` keeps working is unconfirmed; test both live.**

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` ("New integrations should use Responses") | https://docs.grok.com/developers/rest-api-reference/inference/chat-completions |
| Streaming | `stream: true`, SSE ending with `data: [DONE]`; `stream_options.include_usage` sends a final usage chunk | same |
| Responses | `POST /v1/responses` | https://docs.grok.com/overview |
| Models list | `GET /v1/models`, `GET /v1/models/{id}` | https://docs.grok.com/developers/rest-api-reference/inference/models |
| Language models (rich) | `GET /v1/language-models`, `GET /v1/language-models/{id}` | same |
| Image / video model lists | `GET /v1/image-generation-models`, `GET /v1/video-generation-models` | same |
| Embeddings | not found in the current reference (unconfirmed) | - |
| Rerank | none found (unconfirmed) | - |

## OpenAI compatibility

Partial-to-full for Chat Completions. The REST reference says the API is
"compatible with the OpenAI REST API"
(https://docs.grok.com/developers/rest-api-reference, checked 2026-12-18).
From the chat reference (checked 2026-12-18):

- Tools: functions only (JSON schema), max 1000 functions.
- `response_format` accepted; `json_schema` detail not documented on that page
  (unconfirmed).
- `reasoning_effort` accepted; values and default depend on model.
- `max_tokens` is deprecated in favour of `max_completion_tokens`.
- Extra usage fields beyond OpenAI: `cost_in_usd_ticks` (10,000,000,000 ticks
  = $1), `num_sources_used`, `server_side_tool_usage_details`, and
  `prompt_tokens_details.cached_tokens`, `completion_tokens_details.reasoning_tokens`.
- Error body format and OpenAI-style rate-limit headers: unconfirmed.

## Model discovery

Two list endpoints (https://docs.grok.com/developers/rest-api-reference/inference/models,
checked 2026-12-18):

- `GET /v1/models`: OpenAI-style; the page says `context_length` appears only
  in this response.
- `GET /v1/language-models`: per model `id`, `aliases`, `version`, `created`,
  `owned_by`, `input_modalities` (e.g. text, image), `output_modalities`,
  **prices** `prompt_text_token_price`, `completion_text_token_price`,
  `cached_prompt_text_token_price`, `prompt_image_token_price`,
  long-context variants plus `long_context_threshold`, `search_price`
  (prices in **USD cents per 100 million tokens**), and `capabilities`
  (`reasoning_effort` accepted values, `default_reasoning_effort`),
  `fingerprint`. No context-length field and no explicit tool-support flag.

So: context window from `/v1/models`, prices and modalities from
`/v1/language-models`.

## Capabilities

- Streaming: yes.
- Tools: yes (functions); server-side tools (web/X search, code interpreter)
  are reported in usage.
- Vision: yes for models whose `input_modalities` include `image`.
- JSON / structured output: `response_format` accepted (details unconfirmed).
- Reasoning: yes (`reasoning_effort`, reasoning tokens in usage).
- Embeddings: not found (unconfirmed).
- Rerank: no (unconfirmed).

## Pricing and free tier

- Official pricing: https://docs.grok.com/docs/models and
  https://docs.grok.com/developers/pricing (checked 2026-12-18); prices per
  million tokens, with higher long-context rates above a threshold for all
  tokens in the request. Live prices are also in `/v1/language-models`.
- Free tier: no free API tier or free credits are described on the pricing or
  overview pages ("Purchase credits"). Any promotional credits: unconfirmed.
- Billing: prepaid credits and/or postpaid invoicing with a monthly spending
  limit; a soft limit of 0 means "only prepaid credits are used"
  (https://docs.grok.com/developers/rest-api-reference/management/billing,
  checked 2026-12-18).

## Rate limits and usage info

From https://docs.grok.com/docs/key-information/consumption-and-rate-limits (checked 2026-12-18):

- Limits per model: requests per second (derived as RPM/48, minimum 2) and
  tokens per minute; also ramp limits.
- Tiers by cumulative spend since 2026-01-01: Tier 0 ($0), 1 ($50), 2 ($250),
  3 ($1,000), 4 ($5,000), Enterprise; never downgrade.
- 429 "Too Many Requests". Ramp-limit 429s carry `"code": "slow_down"` and a
  `retry-after` header. Other 429s are team limit or temporary model capacity;
  "the error message says which". No other rate-limit headers documented.
- Usage / balance API (Management API key, `https://management-api.x.ai`):
  `GET /v1/billing/teams/{team_id}/prepaid/balance`,
  `GET|POST /v1/billing/teams/{team_id}/postpaid/spending-limits`,
  `POST /v1/billing/teams/{team_id}/usage`
  (https://docs.grok.com/developers/rest-api-reference/management/billing).
- Per-request cost is in the response: `usage.cost_in_usd_ticks`.

Errors (https://docs.grok.com/docs/key-information/debugging, checked 2026-12-18):

| Status | Cause |
|---|---|
| 400 | invalid argument, or **an incorrect API key** |
| 401 | missing authorization header or invalid token |
| 403 | key or team lacks permission, or is blocked |
| 404 | model does not exist, or wrong URL |
| 405, 415, 422 | wrong method, missing JSON body/content type, invalid field |
| 429 | rate limit (or ramp limit / capacity) |
| 500, 503 | not documented on that page (unconfirmed) |

What happens when prepaid credits run out or the spending limit is hit is
**not documented** (unconfirmed status and code).

## Status page

https://status.x.ai (linked from the debugging page, checked 2026-12-18; the
status page itself was not fetched).

## SDK

xAI Python SDK `xai-sdk` (`from xai_sdk import Client`) appears in the
quickstart; the JavaScript example uses the Vercel AI SDK provider
`@ai-sdk/xai`; the OpenAI Python SDK pointed at the xAI base URL is also shown
(https://docs.grok.com/overview, checked 2026-12-18).

## Integration notes for AmericanAI

- Reuse `openai_compat`: yes. Chat Completions is still documented, though xAI
  steers new work to Responses.
- **Base URL:** verify `https://api.x.ai/v1` against `https://api.grok.com/v1`
  live; consider changing the catalogue default to what the docs show now.
- Discovery: call `/v1/models` (context length) **and**
  `/v1/language-models` (prices, modalities, reasoning efforts). Convert
  prices: value / 100 = USD cents per 100M tokens, i.e. USD per 1M tokens =
  value / 10,000. This gives AmericanAI known costs for xAI without
  overrides.
- Cost: `usage.cost_in_usd_ticks` / 1e10 = USD actually charged; prefer it
  over a computed price when present.
- A balance check is possible only with a separate Management API key and
  team id; optional future feature.
- Recommended FailureClass mapping:
  - 429 with `code: slow_down` or rate/capacity message -> `RateLimited`
    (use `retry-after`) -> **Transient**.
  - Credits exhausted / spending limit: status unknown; if it arrives as 429
    or 403 with words like "credits" or "spending limit", map to
    `QuotaExhausted` -> **AccountUnavailable**. Add "spending limit" to the
    keyword list once a live sample is seen.
  - 401, 403 -> `Auth` -> **AccountUnavailable**. Note 400 can also mean a bad
    key; when a 400 body mentions the API key, treat it as `Auth`.
  - 404 -> **ModelIncompatible**.
  - 422 / other 400 -> **Fatal**; 500 / 503 -> **Transient**.
