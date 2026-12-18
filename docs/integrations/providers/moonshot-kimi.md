# Moonshot AI / Kimi

## Summary

Moonshot AI runs the Kimi Open Platform in two separate sites: an international
one (console at `platform.kimi.ai`, API host `api.moonshot.ai`) and a mainland
China one (console at `platform.kimi.com`, API host `api.moonshot.cn`). Both
expose an OpenAI-style Chat Completions API, an Anthropic-compatible Messages
API, a models list with context length and capability flags, and a balance
endpoint. Keys from the two sites are independent and do not work across them.

All facts below checked 2026-12-18 unless marked "unconfirmed".

## Authentication

- Header: `Authorization: Bearer <MOONSHOT_API_KEY>` (HTTP bearer). The key is
  described as "a server-side secret key", created at
  `https://platform.kimi.ai/console/api-keys`.
  Source: https://platform.kimi.ai/docs/api/chat, checked 2026-12-18.
- Key format: not documented (unconfirmed).
- Keys from `platform.kimi.ai` (international) and `platform.kimi.com`
  (domestic) "are fully independent, and mixing them returns a 401 error".
  Sources: https://platform.kimi.com/docs/api/balance.md and
  https://platform.kimi.ai/docs/api/errors.md, checked 2026-12-18.
- OAuth for API use: none documented. The Kimi consumer app and Kimi Code
  subscription are separate products; consumer-subscription cookies or logins
  must not be used.

## Base URL and endpoints

| Site | OpenAI-compatible base | Anthropic-compatible base |
|------|------------------------|---------------------------|
| International | `https://api.moonshot.ai/v1` | `https://api.moonshot.ai/anthropic` |
| Mainland China | `https://api.moonshot.cn/v1` | `https://api.moonshot.cn/anthropic` |

Sources: https://platform.kimi.ai/docs/api/overview.md and
https://platform.kimi.com/docs/api/overview.md, checked 2026-12-18.

Endpoints (international paths; source https://platform.kimi.ai/docs/api/overview.md, checked 2026-12-18):

- Chat: `POST /v1/chat/completions`; streaming via `stream: true` on the same path.
- Responses API: `POST /v1/responses`.
- Anthropic Messages: `POST /anthropic/v1/messages`.
- Models list: `GET /v1/models`.
- Balance: `GET /v1/users/me/balance`.
- Token estimate: `POST /v1/tokenizers/estimate-token-count`.
- Files, batches, and Kimi web-search / fetch tools (`/v1/tools/search`, `/v1/tools/search_pro`, `/v1/tools/fetch`).
- Embeddings: no endpoint listed in the overview (not offered, as far as the docs show).
- Rerank: no endpoint listed.

## OpenAI compatibility

Partial to near-full. The docs do not make a formal compatibility claim, but
the examples use the official OpenAI Python and Node SDKs with `base_url`
pointed at `https://api.moonshot.ai/v1`, and the request and response shapes
follow Chat Completions (`choices`, `delta`, `finish_reason`, `tool_calls`,
`stream_options`). Source: https://platform.kimi.ai/docs/api/chat, checked 2026-12-18.

Differences to expect:

- Reasoning arrives in `delta.reasoning_content` before `delta.content`.
- Extra fields: `prompt_cache_options`, `prompt_cache_key`, Partial Mode, K3
  "dynamic tool loading" via a `system` message carrying `tools`.
- `response_format.json_schema` uses "MFJS (Moonshot Flavored JSON Schema)"
  with `strict` defaulting to `true`.
- Image and video parts accept `ms://<file_id>` references as well as data URIs.
- Errors carry `error.type` values specific to Moonshot (see below).

Source for all of the above: https://platform.kimi.ai/docs/api/chat, checked 2026-12-18.

## Model discovery

Yes: `GET https://api.moonshot.ai/v1/models`. Each item returns `id`,
`object`, `created`, `owned_by`, `context_length`, `supports_image_in`,
`supports_video_in`, `supports_reasoning`. No pricing fields and no
tool-support flag. Source: https://platform.kimi.ai/docs/api/list-models.md, checked 2026-12-18.

## Capabilities

- Streaming: yes; usage in a final chunk with `choices: []` when
  `stream_options.include_usage: true`. The docs warn the usage chunk may not
  arrive if the stream is interrupted.
- Tools: yes; `tool_choice` accepts `auto`, `none`, `required`, or a named function.
- Vision: image and video input (`image_url`, `video_url`) on models that flag it.
- JSON / structured output: `response_format` `json_object` and `json_schema`.
- Reasoning: yes (`reasoning_content`, `completion_tokens_details.reasoning_tokens`).
- Context caching: automatic, with `cached_tokens` / `cache_write_tokens` in usage.
- Embeddings: not offered (no endpoint in the overview).
- Rerank: not offered.

Sources: https://platform.kimi.ai/docs/api/chat and
https://platform.kimi.ai/docs/api/overview.md, checked 2026-12-18.

## Pricing and free tier

- Official pricing: https://platform.kimi.ai/docs/pricing/chat (international).
  Pay-as-you-go, billed per MTok input and output; "Prices exclude applicable
  taxes"; batch for `kimi-k3.1-pro` and `kimi-k3` "billed at 60% of the
  standard price". The per-model numbers did not render in the fetched copy
  (unconfirmed). Checked 2026-12-18.
- Balance currency: USD on the international site
  (https://platform.kimi.ai/docs/api/balance.md); CNY on the mainland site
  (https://platform.kimi.com/docs/api/balance.md). Checked 2026-12-18.
- Free tier: none documented. "A minimum recharge of $1 is required to start
  using the API"; a cumulative recharge of $5 earns a $5 voucher.
  Source: https://platform.kimi.ai/docs/pricing/limits, checked 2026-12-18.
- Model lifecycle: K2 models are "no longer available to newly registered
  users starting October 31, 2026" and planned for retirement by end of
  December 2026. Source: https://platform.kimi.ai/docs/pricing/chat, checked 2026-12-18.

## Rate limits and usage info

- Limits are organisation-level: concurrency, RPM, TPM, TPD; tiers rise with
  cumulative recharge. The tier table did not render in the fetched copy
  (unconfirmed values). Limits "may be temporarily adjusted when cluster load
  reaches capacity". Source: https://platform.kimi.ai/docs/pricing/limits, checked 2026-12-18.
- Rate-limit headers: `X-RateLimit-Limit`, `X-RateLimit-Remaining`,
  `X-RateLimit-Reset` are documented only for the web-search endpoints. For
  `engine_overloaded_error` the docs say to honour `Retry-After`. Whether chat
  responses carry rate-limit headers: unconfirmed.
  Sources: https://platform.kimi.ai/docs/pricing/limits and
  https://platform.kimi.ai/docs/api/errors.md, checked 2026-12-18.
- Balance API: `GET /v1/users/me/balance` returns `data.available_balance`,
  `data.voucher_balance`, `data.cash_balance` (cash can be negative). At
  `available_balance <= 0` inference calls fail. Same key as inference.
  Source: https://platform.kimi.ai/docs/api/balance.md, checked 2026-12-18.

Error codes (source: https://platform.kimi.ai/docs/api/errors.md, checked 2026-12-18):

| Situation | HTTP | `error.type` |
|-----------|------|--------------|
| Bad key / wrong-site key | 401 | `invalid_authentication_error`, `incorrect_api_key_error` |
| No permission / IP not allowed | 403 | `permission_denied_error` |
| Model not found or not permitted | 404 | `resource_not_found_error` |
| Context too long | 400 | `invalid_request_error` ("Input token length too long") |
| Content filter | 400 | `content_filter` |
| Balance or token quota exhausted, account disabled | 429 | `exceeded_current_quota_error` |
| Rate limit (concurrency, RPM, TPM, TPD) | 429 | `rate_limit_reached_error` |
| Server overloaded (not tier-related) | 429 | `engine_overloaded_error` |
| Server error / outage | 500, 503 | `server_error`, `server_unavailable` |
| Gateway timeout (900 s) | 504 | — |

## Status page

`https://status.moonshot.cn` lists components including "API Service",
"Open API" and "Open Platform Portal" and individual models. It appears to be
the official page (logo links to moonshot.cn) but the page itself does not
state ownership. Checked 2026-12-18.

## SDK

No Moonshot-specific SDK is documented; the official docs use the OpenAI
Python and Node SDKs with a custom `base_url`, and the Anthropic-compatible
endpoint for Anthropic SDKs. Source: https://platform.kimi.ai/docs/api/chat, checked 2026-12-18.

## Integration notes for AmericanAI

- **Adapter:** reuse `openai_compat` (`Protocol::OpenAiChat`). Defaults:
  international `https://api.moonshot.ai/v1`; mainland `https://api.moonshot.cn/v1`.
  Offer two catalogue entries (or one entry with a region choice) because keys
  do not cross sites and a mismatch shows up as a 401 that looks like a bad key.
- **Discovery:** `GET /v1/models` works with the existing adapter. `parse_model`
  already reads `context_length`. Map `supports_image_in` → vision and
  `supports_reasoning` → reasoning (needs a small addition; today the adapter
  only reads OpenRouter's `supported_parameters`). No prices are returned, so
  cost stays "unknown" unless the owner enters prices.
- **Balance:** `GET /v1/users/me/balance` uses the same key and could feed
  account health (pre-emptively mark `QuotaExhausted` when
  `available_balance <= 0`). Currency differs by site (USD vs CNY).
- **FailureClass mapping:**
  - 401 / 403 → `Auth` → `AccountUnavailable` (already the default).
  - 429 `exceeded_current_quota_error` → `QuotaExhausted` → `AccountUnavailable`
    (already caught: body contains "quota").
  - 429 `rate_limit_reached_error` → `RateLimited` → `Transient`.
  - 429 `engine_overloaded_error` → `RateLimited` / `Transient` with `Retry-After`.
  - 404 `resource_not_found_error` → `ModelNotFound` → `ModelIncompatible`.
  - 400 "Input token length too long" → should be `ContextTooLong`; the current
    needle list ("context length", "too many tokens", …) does **not** match
    this message, so it falls to `InvalidRequest` (`Fatal`). Add the needle
    "input token length".
  - 400 `content_filter` → `InvalidRequest` (`Fatal`) is reasonable.
  - 500 / 503 / 504 → `Server` → `Transient`.
- **Reasoning content:** keep `reasoning_content` when echoing assistant
  turns that contain tool calls (the docs say to append the assistant message
  unchanged).
- **Data residency:** the mainland site is operated for China
  (`api.moonshot.cn`); the international site uses `api.moonshot.ai`. The
  docs fetched do not state where international requests are processed or
  stored (unconfirmed). Real-name verification requirements for either site
  are not stated in the pages checked (unconfirmed).
