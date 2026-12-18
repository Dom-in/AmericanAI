# DeepSeek

## Summary

DeepSeek's API serves its own models with an OpenAI-compatible format and an
Anthropic-compatible format (plus a Responses API). AmericanAI supports it as
`ProviderKind::DeepSeek` through `openai_compat`, with catalogue base URL
`https://api.deepseek.com/v1`; DeepSeek documents the base as
`https://api.deepseek.com` with no `/v1` (gateway bug GW-26). DeepSeek publishes a **balance endpoint**
usable with an ordinary API key, and its models list now carries context
window, max output, modalities and reasoning-effort levels. Rate limiting is
by **concurrency**, not RPM/TPM. Prices differ between peak and off-peak hours.

Every fact below was checked 2026-12-18 against the linked page unless marked
"unconfirmed".

## Authentication

- `Authorization: Bearer <DEEPSEEK_API_KEY>` (cURL example on
  https://api-docs.deepseek.com/, checked 2026-12-18).
- Key format: not documented on the pages checked (unconfirmed).
- OAuth: none. The DeepSeek chat app login is not an API key.

## Base URL and endpoints

- OpenAI format: `https://api.deepseek.com`; Anthropic format:
  `https://api.deepseek.com/anthropic`
  (https://api-docs.deepseek.com/, checked 2026-12-18). Beta features use
  `https://api.deepseek.com/beta` (search summary of the official docs,
  2026-12-18).
- The documented base has **no `/v1`**. The `/v1` form used by AmericanAI's
  catalogue is not mentioned on the main page (gateway bug **GW-26**); whether
  `https://api.deepseek.com/v1/chat/completions` still works is
  **unconfirmed** (other official paths such as `/v1/tools/search` exist).

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /chat/completions` | https://api-docs.deepseek.com/api/create-chat-completion/ |
| Streaming | `stream: true`; `stream_options.include_usage` (usage on the last content chunk) | same |
| Anthropic Messages | base `https://api.deepseek.com/anthropic` | https://api-docs.deepseek.com/ ; https://api-docs.deepseek.com/guides/anthropic_api/ |
| Responses | documented guide | https://api-docs.deepseek.com/guides/responses_api/ (title only seen) |
| FIM (beta) | `POST /completions` on the beta base | https://api-docs.deepseek.com/api/create-completion/ (title only seen) |
| Models list | `GET /models` | https://api-docs.deepseek.com/api/list-models |
| Balance | `GET /user/balance` | https://api-docs.deepseek.com/api/get-user-balance |
| Embeddings | none found (unconfirmed) | - |
| Rerank | none found (unconfirmed) | - |

## OpenAI compatibility

Mostly full for chat ("an API format compatible with OpenAI/Anthropic",
https://api-docs.deepseek.com/). Differences from
https://api-docs.deepseek.com/api/create-chat-completion/ (checked 2026-12-18):

- Thinking is **on by default**. Control with `thinking: {"type": "enabled"|"disabled"}`
  (takes precedence) or `reasoning_effort` (`none`, `low`, `high`, `max`;
  `minimal`->low, `medium`/`xhigh`->high; default high).
- Reasoning text comes back in a non-OpenAI `reasoning_content` field
  (message and stream deltas).
- `response_format`: only `text` and `json_object` (no `json_schema` listed);
  the prompt must also ask for JSON.
- Tool `strict: true` is beta.
- `stream_options.include_usage` without `stream: true` returns 400; usage
  arrives on the last content chunk rather than a separate chunk.
- `temperature` has no effect in thinking mode; `top_p` is fixed for some
  models in thinking mode; `frequency_penalty` / `presence_penalty` are
  deprecated and ignored.
- Usage adds `prompt_cache_hit_tokens` / `prompt_cache_miss_tokens`.
- Under load, non-streaming responses may be preceded by empty lines and
  streams by `: keep-alive` SSE comments
  (https://api-docs.deepseek.com/quick_start/rate_limit, checked 2026-12-18).

## Model discovery

`GET /models` (https://api-docs.deepseek.com/api/list-models, checked
2026-12-18) returns `id`, `object`, `owned_by`, and optionally `name`,
**`context_window`** (input+output), **`max_output_tokens`**,
**`input_modalities`** (`text`, `image`), `output_modalities`, `effort`
(`supported_levels`, `default_level`), and `api_capabilities.anthropic_messages`.
No pricing and no explicit tool-support flag (the pricing page says both
current models support tool calls).

Current models (https://api-docs.deepseek.com/, checked 2026-12-18):
`deepseek-flash` (DeepSeek-V4.1-Flash-1214) and `deepseek-v4-pro`. The old
`deepseek-v4-flash*` names (`deepseek-v4-flash`, `deepseek-v4-flash-vision-exp`)
are **retired** and redirect to `deepseek-flash`; use the current names in the
catalogue and in saved model choices.

## Capabilities

From https://api-docs.deepseek.com/quick_start/pricing (checked 2026-12-18):

- Streaming: yes.
- Tools: yes (both models).
- Vision: `deepseek-flash` yes; `deepseek-v4-pro` no.
- JSON output: yes (`json_object`).
- Reasoning: yes (thinking mode default on), up to 1M context and up to 384K
  output.
- FIM completion (beta, non-thinking only), chat prefix completion (beta).
- Embeddings: none found (unconfirmed). Rerank: none found (unconfirmed).

## Pricing and free tier

- Official pricing: https://api-docs.deepseek.com/quick_start/pricing
  (checked 2026-12-18), USD per 1M tokens, with cache-hit, cache-miss and
  output prices. **Off-peak is half the peak price**; peak hours are
  01:00-04:00 and 06:00-10:00 UTC Monday-Friday excluding Chinese public
  holidays.
- No free tier is listed. Accounts can hold a "granted balance" (used before
  topped-up balance); how granted balance is obtained and when it expires is
  unconfirmed.

## Rate limits and usage info

- Concurrency limits per account, regardless of key: `deepseek-flash` 2,500,
  `deepseek-v4-pro` 500. Over the limit: HTTP 429. If inference has not
  started after 10 minutes the server closes the connection. Increases are
  requested by form at no extra cost
  (https://api-docs.deepseek.com/quick_start/rate_limit, checked 2026-12-18).
- Rate-limit response headers: none documented (unconfirmed).
- Balance API: `GET /user/balance` returns `is_available` and
  `balance_infos[]` with `currency` (CNY or USD), `total_balance`,
  `granted_balance`, `topped_up_balance` (strings)
  (https://api-docs.deepseek.com/api/get-user-balance, checked 2026-12-18).

Errors (https://api-docs.deepseek.com/quick_start/error_codes, checked 2026-12-18):

| Status | Meaning |
|---|---|
| 400 | Invalid format |
| 401 | Authentication fails (wrong key) |
| 402 | **Insufficient Balance** ("You have run out of balance") |
| 422 | Invalid parameters |
| 429 | Rate limit reached (too fast, or concurrency/QPS limit) |
| 500 | Server error |
| 503 | Server overloaded |

## Status page

https://status.deepseek.com (components include "DeepSeek V4 Pro API
Service", "DeepSeek V4.1 Flash API Service"; no feed link visible) (checked
2026-12-18).

## SDK

No DeepSeek-specific SDK in the docs; examples use the OpenAI Python and Node
SDKs, and the Anthropic SDK for the Anthropic format
(https://api-docs.deepseek.com/, checked 2026-12-18).

## Claude Code on DeepSeek

DeepSeek has no CLI of its own, but it officially documents running Claude
Code against its Anthropic-format endpoint with a DeepSeek API key:
`ANTHROPIC_BASE_URL=https://api.deepseek.com/anthropic`,
`ANTHROPIC_AUTH_TOKEN=<DeepSeek key>`, plus model mappings
([Claude Code guide](https://api-docs.deepseek.com/quick_start/agent_integrations/claude_code/), checked 2026-12-18).
Usage is billed to the DeepSeek balance (no free tier is listed). For
AmericanAI this means the planned Claude Code external runtime could run on
the owner's DeepSeek key, injected into the child process from AmericanAI's
own secret store (see [MUST_SUPPORT.md](../MUST_SUPPORT.md#deepseek)). The
DeepSeek chat app login is not an API key and cannot be used this way.

## Integration notes for AmericanAI

- Reuse `openai_compat`: yes.
- **GW-26:** change the catalogue default to `https://api.deepseek.com` (as
  documented, no `/v1`) unless a live test shows `/v1` still works.
- Replace retired `deepseek-v4-flash*` ids with `deepseek-flash`.
- Parse the richer `/models` fields: `context_window`, `max_output_tokens`,
  `input_modalities` contains `image` -> vision, `effort.supported_levels` ->
  reasoning. `parse_model` in `openai_compat.rs` already reads `name` and
  `context_window`; it does not read `max_output_tokens`,
  `input_modalities` or `effort`.
- Thinking is on by default and costs output tokens. Consider sending
  `thinking: {"type":"disabled"}` (or `reasoning_effort: "none"`) for cheap
  tasks; the gateway should not strip `reasoning_content` from streams in a
  way that breaks parsing.
- Tolerate leading blank lines (non-stream) and `: keep-alive` comment lines
  (stream). An SSE parser that ignores lines starting with `:` handles the
  latter.
- Optional: use `GET /user/balance` for an account-health check and to show
  remaining credit; `is_available: false` means the account cannot serve.
- Pricing is time-of-day dependent; a single override price will be wrong
  half the time. Store peak price, or leave cost unknown.
- Recommended FailureClass mapping:
  - 402 -> `QuotaExhausted` -> **AccountUnavailable** (already handled).
  - 429 -> `RateLimited` -> **Transient** (concurrency; short backoff).
  - 401 -> `Auth` -> **AccountUnavailable**.
  - 400 / 422 -> **Fatal** (unless context-length text -> ModelIncompatible).
  - 500, 503 -> **Transient**.
