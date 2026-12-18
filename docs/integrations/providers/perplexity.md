# Perplexity

## Summary

Perplexity's API platform now has several products on one key and one credit
balance (https://docs.perplexity.ai/api-reference/index, checked 2026-12-18):

- **Orchestrator API**: direct access to many vendors' models (Anthropic,
  OpenAI, Google, xAI, Amazon, Perplexity, open-weight) in OpenAI Chat
  Completions, OpenAI Responses or Anthropic Messages format. Base
  `https://api.perplexity.ai/orchestrator/v1`.
- **Agent API**: `POST /v1/agent` (same as `/v1/responses`). Web-grounded
  agent runs with tools; Open Responses-style `input`/`output`, not
  `messages`/`choices`.
- **Sonar Chat Completions** at `POST https://api.perplexity.ai/chat/completions`
  (alias `POST /v1/sonar`). This is **what our catalogue entry uses today**.
  Its **support ended on 27 September 2026**. "Synchronous and streaming
  requests keep working: they are being reformulated as Agent API requests,
  rolling out gradually by model. Asynchronous Sonar requests ... are no
  longer supported." Source:
  https://docs.perplexity.ai/docs/agent-api/migrate-from-sonar/overview
  (checked 2026-12-18)
- Also Search, Context, Embeddings, Decisions and Monitor APIs.

Status: **active**. Our integration targets a deprecated endpoint (see the
notes at the end).

## Authentication

- Header: `Authorization: Bearer $PERPLEXITY_API_KEY` for all endpoints. Keys
  come from the API Console (https://console.perplexity.ai). Source:
  https://docs.perplexity.ai/api-reference/index (checked 2026-12-18)
- "API credits are purchased separately from Perplexity Pro and Max
  subscriptions. A subscription does not include API credits and is not
  required to use the API." Source:
  https://docs.perplexity.ai/docs/getting-started/projects (checked
  2026-12-18). This matches PROVIDERS.md's subscription warning.
- The Orchestrator API does not accept other vendors' keys. Source:
  https://docs.perplexity.ai/docs/orchestrator/faq (checked 2026-12-18)
- OAuth exists only for the Computer MCP server (OAuth 2.1 + PKCE, scope
  `asi:query`). It is not for the REST API. Source:
  https://docs.perplexity.ai/docs/getting-started/integrations/computer-mcp-server
  (checked 2026-12-18)
- Optional header: `Perplexity-Safety-Identifier`, a stable per-end-user id,
  so that abuse blocks land on one user and not on the whole organization.
  Source: https://docs.perplexity.ai/docs/orchestrator/faq (checked 2026-12-18)

## Base URL and endpoints

| Purpose | Method and URL | Source (checked 2026-12-18) |
|---|---|---|
| Chat (Orchestrator, OpenAI format) | `POST https://api.perplexity.ai/orchestrator/v1/chat/completions` | https://docs.perplexity.ai/docs/orchestrator/quickstart |
| Streaming | same, `stream: true`; usage via `stream_options: {"include_usage": true}` | same |
| Models (Orchestrator) | `GET https://api.perplexity.ai/orchestrator/v1/models`; one model `GET .../models/{model}` | https://docs.perplexity.ai/api-reference/gateway-models-get |
| Agent API | `POST https://api.perplexity.ai/v1/agent` | https://docs.perplexity.ai/api-reference/agent-post |
| Models (Agent API) | `GET https://api.perplexity.ai/v1/models` | https://docs.perplexity.ai/api-reference/models-get |
| Sonar chat (deprecated) | `POST https://api.perplexity.ai/chat/completions` (= `/v1/sonar`) | https://docs.perplexity.ai/docs/agent-api/migrate-from-sonar/overview |
| Embeddings | `POST https://api.perplexity.ai/v1/embeddings` | https://docs.perplexity.ai/api-reference/index |
| Rerank | no rerank endpoint; the Decisions API "can rerank search results" with yes/no probabilities | https://docs.perplexity.ai/docs/decisions/decisions |

## OpenAI compatibility

- **Orchestrator API: full Chat Completions format.** Its OpenAPI says it
  follows "the OpenAI Chat Completions wire format". The documented parameters
  include `tools`, `tool_choice`, `response_format`, `stream_options`,
  `reasoning_effort`, `max_completion_tokens` and `image_url` content parts.
  "Every model supports the Chat Completions, Responses, and Messages formats;
  individual features depend on the model." Unsupported field values return
  HTTP 400 with the exact problem in `error.message`. Sources:
  https://docs.perplexity.ai/api-reference/gateway-chat-completions-post,
  https://docs.perplexity.ai/docs/orchestrator/quickstart,
  https://docs.perplexity.ai/docs/orchestrator/faq (checked 2026-12-18)
- A default output cap applies when `max_tokens`/`max_completion_tokens` is
  omitted. Reasoning is returned in `reasoning_content`. Same FAQ.
- **Sonar (current catalogue target): partial**, with Perplexity-specific
  search fields. It is deprecated and being re-routed through the Agent API.
- **Agent API: not Chat Completions** (Open Responses shape).

## Model discovery

- **Orchestrator** `GET /orchestrator/v1/models` (Bearer auth) returns
  `data[]` with `id` (for example `perplexity/kimi-k3`), `object`, `created`,
  `owned_by`, and `pricing{input, output, cache_write, cache_read, unit}`.
  `unit` is `usd_per_1m_tokens`. **No context window, modality or tool
  fields** are returned. Source:
  https://docs.perplexity.ai/api-reference/gateway-models-get (checked
  2026-12-18). Context windows and output limits are on
  https://docs.perplexity.ai/docs/orchestrator/models.
- **Agent API** `GET /v1/models` returns ids plus `pricing` in USD per 1M
  tokens. Source: https://docs.perplexity.ai/api-reference/models-get
  (checked 2026-12-18)
- **Our current base URL** `https://api.perplexity.ai` + `/models` is
  **not a documented endpoint**. The catalogue note "Model listing may be
  unavailable: add model ids manually" is accurate for the current
  configuration, but it is no longer necessary.

## Capabilities

Orchestrator API, per model (checked 2026-12-18):

| Capability | Status | Source |
|---|---|---|
| Streaming | yes | https://docs.perplexity.ai/docs/orchestrator/quickstart |
| Tools | yes (schema), per model | https://docs.perplexity.ai/api-reference/gateway-chat-completions-post |
| Vision | `image_url` parts, per model | same |
| JSON / structured | `response_format`, per model | same |
| Reasoning | `reasoning_effort`; `reasoning_content` in responses | https://docs.perplexity.ai/docs/orchestrator/reasoning-and-caching |
| Embeddings | yes (`pplx-embed-*`) | https://docs.perplexity.ai/docs/getting-started/pricing |
| Rerank | Decisions API only | https://docs.perplexity.ai/docs/decisions/decisions |
| Built-in web search | Agent API and Sonar only, not Orchestrator | https://docs.perplexity.ai/docs/orchestrator/quickstart |

## Pricing and free tier

- Pricing: https://docs.perplexity.ai/docs/getting-started/pricing and the
  per-model rate card at https://docs.perplexity.ai/docs/orchestrator/models
  (checked 2026-12-18). The Orchestrator bills per token with no per-request
  fee; 429s are not billed.
- **No free tier.** Usage is prepaid with credits. Some new accounts receive a
  one-time **sign-up credit** that "expires 60 days after it is added".
  "Sign-up credits alone do not unlock the Agent API, the Orchestrator API, or
  batch creation." Source: https://docs.perplexity.ai/docs/resources/changelog
  (November 2026 entry, checked 2026-12-18)
- **Model access is tier-gated.** Tier 0 is $0 purchased; Tier 1 is $50+;
  Tier 2 is $250+, and so on up to Tier 5 at $5,000+. OpenAI and Anthropic
  models need Tier 1 or 2. Sources:
  https://docs.perplexity.ai/docs/admin/rate-limits-usage-tiers,
  https://docs.perplexity.ai/docs/orchestrator/quickstart (checked 2026-12-18)

## Rate limits and usage info

- Orchestrator: when rate limited, or when an upstream model is overloaded, the
  API returns `429` with a **`Retry-After`** header. The body
  `error.message` tells the limits apart:
  - "Request rate limit exceeded, please try again later." (request limit)
  - "Token rate limit exceeded, please try again later." (TPM/TPH)

  `error.type` is `rate_limit_error` on `/chat/completions`. Source:
  https://docs.perplexity.ai/docs/admin/rate-limits-usage-tiers (checked 2026-12-18)
- No `x-ratelimit-*` headers are documented (**unconfirmed**).
- Usage/balance API for API credits: none found. Usage is on the console
  Billing page (Admins only). The Analytics API
  (`/v1/analytics/computer/usage`) covers Perplexity Enterprise and Computer
  usage with a special key, not API credit balance. Sources:
  https://docs.perplexity.ai/docs/getting-started/projects,
  https://docs.perplexity.ai/docs/admin/computer-analytics-api (checked 2026-12-18)

Errors (Orchestrator FAQ https://docs.perplexity.ai/docs/orchestrator/faq;
general FAQ https://docs.perplexity.ai/docs/resources/faq; checked 2026-12-18):

| HTTP | Meaning |
|---|---|
| 401 | key missing, invalid or deleted |
| 402 | **credits exhausted** ("If your account runs out of credits, requests can return 402") **or model needs a higher usage tier** ("The model '...' requires usage tier 2 or higher ...") |
| 403 | model not allowed: ZDR restriction, org access settings, or org access restriction |
| 400 | invalid field values; `perplexity/auto` routing with no compatible model |
| 429 | request or token rate limit, or upstream overloaded (with `Retry-After`) |

## Status page

https://status.perplexity.com, with a JSON summary at
`https://status.perplexity.com/api/v1/summary`. Source:
https://docs.perplexity.ai/docs/resources/status (checked 2026-12-18)

## SDK

The official `perplexityai` (Python) and `@perplexity-ai/perplexity_ai`
(TypeScript) packages wrap the Agent, Search and other APIs. The Orchestrator
API is used with the OpenAI or Anthropic SDKs. Sources:
https://docs.perplexity.ai/docs/sdk/overview,
https://docs.perplexity.ai/docs/orchestrator/quickstart (checked 2026-12-18)

## Integration notes for AmericanAI

**Verification of our existing catalogue entry** (`crates/aai-gateway/src/catalog.rs`):

| Our note | Finding |
|---|---|
| Protocol OpenAI-compatible | True for Sonar (deprecated) and for the Orchestrator API |
| Base `https://api.perplexity.ai` | Reaches **Sonar** `/chat/completions`, whose support **ended 27 Sep 2026**; it is being re-routed to the Agent API |
| Key required | Correct |
| "Search-grounded models" | True for Sonar and the Agent API; **not** true for the Orchestrator API (no built-in search) |
| "Model listing may be unavailable: add model ids manually" | Correct for the current base (`/models` there is undocumented); not true for the Orchestrator base |

Recommendations:
- **Change the default base URL to `https://api.perplexity.ai/orchestrator/v1`.**
  - Chat, streaming with usage, tools and discovery then work through the
    existing `openai_compat` adapter.
  - `parse_model` already maps `pricing.input`/`pricing.output` as USD per
    million, so costs become known. No context window is returned.
  - Update the note to say that the Orchestrator API offers many vendors'
    models without web search, and that some models need a higher usage tier.
- If search-grounded answers are wanted, that is the Agent API (`/v1/agent`,
  Open Responses shape). It needs a native adapter, or a Responses-format
  adapter, if one is ever added. Do not keep relying on Sonar.
- **Error classification gaps:**
  - 402 is overloaded. For the tier-gated case ("requires usage tier"), the
    account is fine and only the model is unavailable, so it should be
    `ModelIncompatible`. `from_http` maps every 402 to `QuotaExhausted`
    (AccountUnavailable), which would bench a healthy account. Match
    "requires usage tier".
  - 403 for model access (ZDR, org settings) is classed as `Auth`
    (AccountUnavailable). It should be `ModelIncompatible`.
  - 429 → `RateLimited`, honoring `Retry-After`. This is correct.
- Recommended `FailureClass`: 401 → AccountUnavailable; 402 credits →
  AccountUnavailable; 402 tier / 403 model access → ModelIncompatible; 429 →
  Transient; 5xx → Transient; 400 → Fatal (routing "not available" →
  ModelIncompatible).
- PROVIDERS.md lists Perplexity's models as "entered manually". Update that
  if the base URL changes.
