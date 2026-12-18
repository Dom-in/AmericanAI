# Vercel AI Gateway

## Summary

Vercel AI Gateway is a hosted gateway in front of many model vendors
(Anthropic, OpenAI, Google, xAI and others), reached with one key, billed
from prepaid "AI Gateway Credits" at the provider's list price with no token
markup. It exposes OpenAI Chat Completions, OpenAI Responses, Anthropic
Messages and OpenResponses formats, a rich models endpoint with prices, and a
credits endpoint. It is not in the AmericanAI catalogue today; it would work
as a `Custom` account with base URL `https://ai-gateway.vercel.sh/v1`.

Sources: https://vercel.com/docs/ai-gateway/openai-compat and
https://vercel.com/docs/ai-gateway/pricing (checked 2026-12-18).

## Authentication

- API key: `Authorization: Bearer <AI_GATEWAY_API_KEY>`. The team is inferred
  from the key.
- Vercel OIDC token: same header; only for code running on Vercel
  deployments, so not relevant to a desktop app. If both are sent, the API key
  wins, even when invalid.
- Key format/prefix: **unconfirmed**.

Source: https://vercel.com/docs/ai-gateway/sdks-and-apis/rest-api (checked 2026-12-18)

The pricing page mentions "API credits claimed through eligible ChatGPT or
Claude subscriptions"; those grants stay in the linked provider organisation
and are used through that provider's own API key (BYOK). They are not a way to
use a consumer subscription login.
Source: https://vercel.com/docs/ai-gateway/pricing (checked 2026-12-18)

## Base URL and endpoints

Base URL: `https://ai-gateway.vercel.sh/v1`. Regional endpoints
`eu.ai-gateway.vercel.sh` / `us.ai-gateway.vercel.sh` exist on paid plans and
add a 5% surcharge (pricing page).

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` | https://vercel.com/docs/ai-gateway/openai-compat |
| Streaming | `stream: true` on chat | same (links a streaming page) |
| Responses API | documented separately | https://vercel.com/docs/ai-gateway/sdks-and-apis/rest-api |
| Anthropic Messages | documented separately | same |
| Models list | `GET /v1/models` (no auth needed) | same |
| Model endpoints (per provider) | `GET /v1/models/{creator}/{model}/endpoints` | same |
| Embeddings | `POST /v1/embeddings` | https://vercel.com/docs/ai-gateway/openai-compat |
| Rerank | Models of `type: "reranking"` exist in the catalogue; a rerank HTTP endpoint is **unconfirmed** | rest-api page |
| Credits | `GET /v1/credits` | rest-api page |
| Generation lookup | `GET /v1/generation?id=gen_...` | same |
| Spend report | `GET /v1/report` (not on Hobby or Pro trial) | same |

## OpenAI compatibility

**Full for chat completions** ("implements the same specification as the
OpenAI Chat Completions API"), with tool calling, structured outputs,
streaming, file attachments (images and PDFs) and reasoning.
Source: https://vercel.com/docs/ai-gateway/openai-compat (checked 2026-12-18)

Differences:

- Model ids are `creator/model` (for example `anthropic/claude-opus-5`).
- Extra routing options (provider order, fallbacks, BYOK) go in provider
  options; see the advanced configuration page linked from the same source.
- Generation ids (`gen_<ulid>`) are returned in the `id` field and injected
  into the first stream chunk.
  Source: https://vercel.com/docs/ai-gateway/observability-and-spend/usage (checked 2026-12-18)
- Error body: `{"error": {"message", "type", "param", "code"}}`; an upstream
  provider's 429 can carry the provider's own body.
  Sources: openai-compat page and https://vercel.com/docs/ai-gateway/rate-limits (checked 2026-12-18)

## Model discovery

`GET /v1/models`, no authentication required, OpenAI list format with extra
fields per model:
Source: https://vercel.com/docs/ai-gateway/sdks-and-apis/rest-api (checked 2026-12-18)

- `id`, `object`, `created` (same value for all; use `released`), `released`,
  `owned_by`, `name`, `description`
- `context_window` (tokens), `max_tokens` (max output tokens)
- `type`: `language`, `embedding`, `reranking`, `image`, `video`, `speech`,
  `transcription`, `realtime`
- `tags`: capability tags such as `tool-use`, `reasoning`, `vision`,
  `file-input`
- `modalities.input` / `modalities.output`: `text`, `image`, `pdf`, `audio`,
  `video`
- `supported_parameters` (optional), `reasoning_options` (optional)
- `pricing`: `input`, `output`, `input_cache_read`, `input_cache_write`,
  `image`, `web_search`, and tiered `input_tiers` / `output_tiers`.
  **Values are strings in USD per token** (sample: `"input": "0.000002"`).

`GET /v1/models?include_availability` (authenticated) adds
`model_eligibility` per model and account-level `request_context_availability`
(team blocking, verification, funds, quota). This is a useful "can this key
actually call this model" check. A blocked request returns `429` with
`Retry-After: 60`. Same source.

`GET /v1/models/{creator}/{model}/endpoints` gives per-provider
`context_length`, `max_completion_tokens`, `pricing.prompt`/`completion`,
`supported_parameters`, uptime, latency and throughput. Same source.

## Capabilities

From the openai-compat page and model fields (checked 2026-12-18):

- Streaming: yes.
- Tools: yes, per model (`tags` contains `tool-use`).
- Vision / files: yes, per model (`tags` `vision`, `file-input`;
  `modalities.input`).
- JSON / structured output: yes (structured outputs page).
- Reasoning: yes (`reasoning_options`, reasoning page).
- Embeddings: yes, `/v1/embeddings`.
- Rerank: **unconfirmed** over HTTP.

## Pricing and free tier

Source: https://vercel.com/docs/ai-gateway/pricing (checked 2026-12-18)

- No markup on tokens; you pay the provider's list price. Rates are listed at
  https://vercel.com/ai-gateway/models and in the models API.
- Free tier: every Vercel team gets a monthly included credit, usable only on
  a subset of models (https://vercel.com/ai-gateway/models?freeTier=true),
  with lower per-model rate limits. Free credits start with the first
  request. **Buying credits moves the team to the paid tier and the monthly
  free credit stops.**
- The amount: earlier Vercel pages state "$5 AI Gateway Credits every 30 days"
  (cited in search results from vercel.com docs); the current pricing page
  does not state a figure, so the amount is **unconfirmed**. Community threads
  report renewals not happening; not guaranteed.
- BYOK is available on the paid tier only, needs a positive purchased balance,
  and by default falls back to Vercel's keys (billed to credits) when the
  user's key fails.
- Add-on surcharges (ZDR, team-wide restrictions, regional hosting, BYOK
  without fallback) are charged against credits.

## Rate limits and usage info

- `GET /v1/credits` → `balance` (USD string, excluding Token Pass),
  `total_used` (USD string, to date), `token_pass` (`granted`, `remaining`,
  `resets_at`, or `null`).
  Source: https://vercel.com/docs/ai-gateway/sdks-and-apis/rest-api (checked 2026-12-18)
- `GET /v1/generation?id=...` → `total_cost`, `market_cost`, `is_byok`,
  `provider_name`, `finish_reason`, `latency`, token counts. Usage is ingested
  asynchronously; a lookup straight after the request can return "Usage event
  not found". Same source.
- Rate limits: free tier has lower per-model limits; the paid tier removes
  them (provider limits still apply). Numbers are deliberately not published.
  `429` body `{"error":{"message":"Rate limit exceeded","type":"rate_limit_exceeded"}}`;
  some 429s carry `retry-after` (seconds or HTTP date).
  Source: https://vercel.com/docs/ai-gateway/rate-limits (checked 2026-12-18)
- Error codes (openai-compat and rate-limits pages, checked 2026-12-18):
  - `401` invalid or missing auth
  - `402` no positive credit balance, or a budget reached its limit
    (`quota_for_entity_exceeded` for budgets)
  - `403` insufficient permissions, or a feature needs a paid plan
    (for example regional endpoints on Hobby)
  - `404` model or endpoint not found
  - `429` rate limit (gateway or upstream)
  - `500` server error; `503` backing service unavailable

## Status page

https://www.vercel-status.com — has an "AI Gateway" component (checked
2026-12-18).

## SDK

The AI SDK (`ai`, with the built-in gateway provider or
`@ai-sdk/openai-compatible`) and the OpenAI SDKs with the base URL above.
Source: https://vercel.com/docs/ai-gateway/openai-compat (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** `openai_compat` works for chat, streaming and tools. It can be
  added as a new `ProviderKind` with default base URL
  `https://ai-gateway.vercel.sh/v1`, or used today as `Custom`.
- **Pricing bug to avoid:** `parse_model` treats `pricing.input`/`output` as
  USD **per million** (the Together convention). Vercel sends USD **per token**
  under the same names, so prices would be recorded a million times too low.
  A Vercel kind must multiply by 1e6 (or detect per-token strings). Also read
  `max_tokens` as max output, `tags`/`modalities.input` for tools, vision and
  reasoning, and skip non-`language` `type`s for chat.
- **Connection test:** `/v1/models` needs no auth, so use `GET /v1/credits`
  as the key check; it also gives a balance for account health.
- **Recommended FailureClass mapping:**

| Response | ProviderError | FailureClass |
|---|---|---|
| 401 | Auth | AccountUnavailable |
| 402 (no balance / budget) | QuotaExhausted | AccountUnavailable |
| 403 (plan or permission) | Auth | AccountUnavailable |
| 404 | ModelNotFound | ModelIncompatible |
| 429 | RateLimited (honour `retry-after`) | Transient |
| 429 on free tier, model not free-eligible | likely 402/403; **unconfirmed** | AccountUnavailable |
| 400 with context-length text | ContextTooLong | ModelIncompatible |
| 500 / 503 | Server | Transient |

The generic `from_http` already produces this mapping.
