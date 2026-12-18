# MiniMax

## Summary

MiniMax runs an international platform (`platform.minimax.io`, API host
`api.minimax.io`, optional US hosting at `api-us.minimax.io`) and a mainland
China platform (`platform.minimax.cn`, API host `api.minimax.cn`). Text models
are reachable through an OpenAI-compatible Chat Completions API and an
Anthropic-compatible Messages API (the docs recommend the Anthropic SDK). There
is a models list (ids only), an Admin API for balance, and a separate
subscription product ("M Plan") with its own key and usage windows.

All facts below checked 2026-12-18 unless marked "unconfirmed".

## Authentication

- HTTP bearer: `Authorization: Bearer <API key>`. The OpenAPI spec lists
  "HTTP: Bearer Auth"; keys are under Account Management > API Keys.
  Source: https://platform.minimax.io/docs/api-reference/models/openai/list-models.md, checked 2026-12-18.
- Key types (source: https://platform.minimax.io/docs/guides/quickstart-preparation.md, checked 2026-12-18):
  - **Pay-as-you-go API Key**: "supports all modality models".
  - **M Plan Subscription Key**: "used for M Plan subscriptions and purchased
    Credits". The pay-as-you-go key "is separate from your M Plan API key and
    cannot be used interchangeably with it"
    (https://platform.minimax.io/docs/m-plan/usage-rules.md, checked 2026-12-18).
  - **Admin key** (`MINIMAX_ADMIN_API_KEY`) for the Admin API; a normal key
    gets HTTP 403 `token_type_mismatch`
    (https://platform.minimax.io/docs/api-reference/admin/account/balance.md, checked 2026-12-18).
- Key format: not documented (unconfirmed).
- OAuth for API use: none documented. Consumer subscription logins or cookies
  must not be used.

## Base URL and endpoints

| Site | OpenAI-compatible | Anthropic-compatible |
|------|-------------------|----------------------|
| International | `https://api.minimax.io/v1` | `https://api.minimax.io/anthropic` |
| US hosting (pay-as-you-go keys only; MiniMax-M4 and M4-Highspeed) | `https://api-us.minimax.io/v1` | `https://api-us.minimax.io/anthropic` |
| Mainland China | `https://api.minimax.cn/v1` | `https://api.minimax.cn/anthropic` |

Sources: https://platform.minimax.io/docs/guides/quickstart-preparation.md and
https://platform.minimax.cn/docs/guides/quickstart-preparation, checked 2026-12-18.

- Chat (and streaming with `stream: true`): `POST https://api.minimax.io/v1/chat/completions`
  (https://platform.minimax.io/docs/api-reference/text-chat-openai.md, checked 2026-12-18).
- Models list: `GET https://api.minimax.io/v1/models`
  (https://platform.minimax.io/docs/api-reference/models/openai/list-models.md, checked 2026-12-18).
  An Anthropic-style models list also exists
  (https://platform.minimax.io/docs/api-reference/models/anthropic/list-models.md, not opened).
- Anthropic count tokens: documented at
  https://platform.minimax.io/docs/api-reference/text-chat-anthropic-count-tokens.md (not opened).
- Embeddings: not listed in the documentation index
  (https://platform.minimax.io/docs/llms.txt, checked 2026-12-18). Unconfirmed / not found.
- Rerank: not listed. Unconfirmed / not found.

## OpenAI compatibility

Partial. The docs say the API "now supports the OpenAI API format".
Differences (source: https://platform.minimax.io/docs/api-reference/text-openai-api, checked 2026-12-18):

- `presence_penalty`, `frequency_penalty`, `logit_bias` and others are ignored.
- `n` only supports 1.
- Deprecated `function_call` is unsupported; use `tools`.
- `temperature` fixed at 1 and `top_p` fixed at 0.95 on MiniMax models.
- `max_tokens` counts thinking tokens; `max_completion_tokens` is recommended.
- Reasoning arrives in `reasoning_content`; for multi-turn tool use the full
  assistant message including reasoning must be sent back.
- Extra parameters: `reasoning_effort` (`low` … `max`), `thinking`
  (`adaptive` / `enabled` / `disabled`), `service_tier` (`priority` costs 1.5×).
- `response_format` is not in the request schema
  (https://platform.minimax.io/docs/api-reference/text-chat-openai.md, checked 2026-12-18).
- **Error shape differs:** errors are reported in a `base_resp` object with
  `status_code` and `status_msg`; the page shows only an HTTP 200 response and
  does not document HTTP status codes for errors
  (https://platform.minimax.io/docs/api-reference/text-chat-openai.md, checked 2026-12-18).
  Whether errors arrive with HTTP 200 and a non-zero `base_resp.status_code`
  is unconfirmed but must be assumed possible.

## Model discovery

`GET /v1/models` exists. Each item returns only `id`, `object`, `created`,
`owned_by`; no context window, pricing, modalities or tool flags.
Source: https://platform.minimax.io/docs/api-reference/models/openai/list-models.md, checked 2026-12-18.
Context windows are on the model pages (all listed text models: 1,000,000
tokens per https://platform.minimax.io/docs/api-reference/text-openai-api, checked 2026-12-18).

## Capabilities

Source: https://platform.minimax.io/docs/api-reference/text-openai-api, checked 2026-12-18, unless noted.

- Streaming: yes; usage in the last chunk with `stream_options.include_usage: true`.
- Tools: yes (`tools`, function type).
- Vision: image (`image_url`) and video (`video_url`) input; no audio input.
- JSON / structured output: not documented in the Chat Completions schema (unconfirmed).
- Reasoning: yes (`reasoning_content`, `reasoning_effort`, `thinking`).
- Embeddings / rerank: not found in the docs index (unconfirmed).

## Pricing and free tier

- Official pricing: https://platform.minimax.io/docs/guides/pricing (USD,
  "All prices are in USD"). Example per 1M tokens: MiniMax-M4 $0.80 input /
  $3.10 output; MiniMax-M3.1-Flash $0.15 / $0.60; US hosting costs more
  (M4 $1.20 / $4.65). Checked 2026-12-18.
- Mainland pricing is on the `platform.minimax.cn` site (not fetched; currency
  presumably CNY, unconfirmed).
- Free tier / trial credits: not mentioned on the pricing page or the account
  FAQ (https://platform.minimax.io/docs/faq/about-account.md). Checked 2026-12-18. Unconfirmed.
- M Plan: subscription with 5-hour and weekly usage windows (tiers Go,
  Explore, Build, Scale). Source: https://platform.minimax.io/docs/m-plan/usage-rules.md, checked 2026-12-18.
  The pages checked do not state whether the M Plan key may be used by
  arbitrary third-party applications (unconfirmed).

## Rate limits and usage info

- Per-account limits; text models 200 RPM / 10,000,000 TPM each.
  Source: https://platform.minimax.io/docs/guides/rate-limits, checked 2026-12-18.
- Rate-limit response headers: not documented (unconfirmed).
- Balance API (pay-as-you-go wallet only): `GET https://api.minimax.io/v1/admin/balance`
  with an **Admin key**; returns `available_amount`, `cash_balance`,
  `voucher_balance`, `overdraft_limit`, `owed_amount`, `currency`
  (`USD` global / `CNY` mainland), `balance_as_of`. Up to ~10 s stale; 120
  requests/minute. Source: https://platform.minimax.io/docs/api-reference/admin/account/balance.md, checked 2026-12-18.
- Costs API: https://platform.minimax.io/docs/api-reference/admin/billing/costs.md (not opened).
- M Plan usage: `GET https://api.minimax.io/backend/account/token_plan/remains_percent`
  with the M Plan key; returns used percentages and reset times for the
  5-hour and weekly windows. Source: https://platform.minimax.io/docs/m-plan/usage-rules.md, checked 2026-12-18.

Error codes (`base_resp.status_code`; source: https://platform.minimax.io/docs/api-reference/errorcode, checked 2026-12-18):

| Situation | Code |
|-----------|------|
| Auth failure | 1004; invalid API key 2049 |
| Rate limit | 1002; 1041 connection limit; 2045/2046/2047 growth limits; 1039 token limit |
| Balance / credit exhausted | 1008 insufficient balance; 2053 insufficient credit |
| M Plan window exhausted | 2056 (resets next 5-hour window); 2062; 2067 |
| Plan does not include model | 2061, 2068 |
| Wrong key type | 2057 ("not token plan token") |
| Model missing / retired | 2022, 2069 |
| Invalid params | 2013 |
| Content flagged | 1026 (input), 1027 (output) |
| Server / overload / outage | 1000, 1001, 1024, 1033, 2064 (high load), 2066 (timeout) |

## Status page

`https://status.minimax.io` (MiniMax branding, "Powered by Flashduty"; has a
"Text Models" component). Checked 2026-12-18.

## SDK

No MiniMax-specific text SDK is required. The docs recommend the Anthropic
SDK and also document the OpenAI SDK and the Vercel AI SDK.
Sources: https://platform.minimax.io/docs/guides/quickstart-preparation.md and
https://platform.minimax.io/docs/llms.txt, checked 2026-12-18.

## Integration notes for AmericanAI

- **Adapter:** the `openai_compat` adapter can carry chat, tools and
  streaming, but it is **not sufficient on its own** because errors may come
  back in `base_resp` rather than as HTTP status codes. Recommended: reuse
  `openai_compat` with a small MiniMax hook that, after any 200 response (and
  on each SSE chunk), checks `base_resp.status_code != 0` and converts it to a
  `ProviderError`. Alternatively use the Anthropic-compatible endpoint with
  the existing Anthropic adapter (MiniMax recommends it); error behaviour
  there is likewise unconfirmed.
- **Regions:** catalogue entries or a region choice for international
  (`https://api.minimax.io/v1`), US hosting (`https://api-us.minimax.io/v1`,
  pay-as-you-go keys, limited models) and mainland China
  (`https://api.minimax.cn/v1`).
- **Discovery:** `/v1/models` gives ids only; context windows and prices must
  come from overrides. Cost stays "unknown" unless entered.
- **Sampling:** do not rely on `temperature` / `top_p`; they are fixed.
- **FailureClass mapping (from `base_resp.status_code`):**
  - 1004, 2049 → `Auth` → `AccountUnavailable`.
  - 1008, 2053, 2056, 2062, 2067 → `QuotaExhausted` → `AccountUnavailable`.
  - 1002, 1039, 1041, 2045, 2046, 2047 → `RateLimited` → `Transient`.
  - 2022, 2061, 2068, 2069 → `ModelNotFound` / `Unsupported` → `ModelIncompatible`.
  - 2057 → `Auth` (wrong key type) → `AccountUnavailable`.
  - 2013, 1026, 1027 → `InvalidRequest` → `Fatal`.
  - 1000, 1001, 1024, 1033, 2064, 2066 → `Server` → `Transient`.
- **Balance:** the Admin balance endpoint needs a separate Admin key; it would
  need a second secret per account, so treat it as optional.
- **M Plan keys:** AmericanAI should ask for a pay-as-you-go key. Using an M
  Plan subscription key in a third-party app is not addressed in the pages
  checked (unconfirmed); do not suggest it.
- **Data residency:** mainland traffic goes to `api.minimax.cn`, international
  to `api.minimax.io`, and US hosting is "by partners" per the pricing page.
  Where international requests are processed is not stated in the pages
  checked (unconfirmed). Account real-name verification for the mainland site
  is not mentioned in the quickstart (unconfirmed).
