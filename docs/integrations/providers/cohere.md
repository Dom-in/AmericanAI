# Cohere

## Summary

Cohere's API (Command chat models, Embed, Rerank). AmericanAI supports it as
`ProviderKind::Cohere` through Cohere's OpenAI **Compatibility API** at
`https://api.cohere.ai/compatibility/v1`, which is documented. The native API
is v2 at `https://api.cohere.com/v2/...`. Two things matter for AmericanAI:
the Compatibility API documents **no models endpoint**, and Cohere has an
official free **trial key** with tight limits that "are not permitted to be
used for production or commercial purposes".

Every fact below was checked 2026-12-18 against the linked page unless marked
"unconfirmed".

## Authentication

- `Authorization: Bearer <token>` (https://docs.cohere.com/reference/chat,
  checked 2026-12-18). The Compatibility API uses the Cohere key as the OpenAI
  client's API key (https://docs.cohere.com/docs/compatibility-api, checked
  2026-12-18).
- Two key kinds: **Trial** (free, rate limited) and **Production** (paid);
  production keys need Owner privileges and an application form
  (https://cohere.com/pricing and https://docs.cohere.com/docs/rate-limits,
  checked 2026-12-18).
- Key format: not documented (unconfirmed).
- OAuth: none found.

## Base URL and endpoints

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| Compat base | `https://api.cohere.ai/compatibility/v1` | https://docs.cohere.com/docs/compatibility-api |
| Chat (compat) | `POST .../compatibility/v1/chat/completions` | same |
| Embeddings (compat) | `POST .../compatibility/v1/embeddings` | same |
| Audio transcription (compat) | supported, up to 25 MB | same |
| Chat (native) | `POST https://api.cohere.com/v2/chat` | https://docs.cohere.com/reference/chat |
| Streaming (native) | `stream: true`, SSE event stream (event types not captured) | same |
| Models list (native only) | `GET https://api.cohere.com/v1/models` | https://docs.cohere.com/reference/list-models |
| Embeddings (native) | `POST https://api.cohere.com/v2/embed` (`model`, `input_type` required) | https://docs.cohere.com/reference/embed |
| Rerank (native) | `POST https://api.cohere.com/v2/rerank` (`model`, `query`, `documents`) | https://docs.cohere.com/reference/rerank |

## OpenAI compatibility

Partial (https://docs.cohere.com/docs/compatibility-api, checked 2026-12-18):

- Supported chat params: `model`, `messages`, `stream`, `reasoning_effort`,
  `response_format`, `tools`, `temperature`, `max_tokens`, `stop`, `seed`,
  `top_p`, `frequency_penalty`, `presence_penalty`.
- Unsupported: `store`, `metadata`, `logit_bias`, `top_logprobs`, **`n`**,
  `modalities`, `prediction`, `audio`, `service_tier`,
  **`parallel_tool_calls`**. Whether `stream_options` is honoured is not
  listed (unconfirmed, so streaming usage may be missing).
- `reasoning_effort`: only `none` and `high` ("`medium` and `low` are not
  supported").
- Structured output via JSON schema in `response_format` ("guarantees that
  the response will strictly follow the schema"); tools support `strict`.
- Embeddings: `dimensions` and `user` unsupported. Cohere-specific options
  (documents, citations, `input_type`, connectors) are unavailable.
- **No models endpoint** is documented for the Compatibility API.

## Model discovery

Native `GET https://api.cohere.com/v1/models`
(https://docs.cohere.com/reference/list-models, checked 2026-12-18):

- Query: `page_size` (1-1000, default 20), `page_token`, `endpoint` filter
  (`chat`, `embed`, `classify`, `summarize`, `rerank`, `rate`, `generate`),
  `default_only`.
- Per model: `name` (the id to send), `is_deprecated`, `endpoints`,
  `finetuned`, **`context_length`**, `tokenizer_url`, `default_endpoints`,
  **`features`** (list; values not enumerated on the page, unconfirmed),
  `sampling_defaults`. Response has `models` (not `data`) and
  `next_page_token`.
- No pricing, no max output, no explicit vision flag (may be in `features`,
  unconfirmed).

## Capabilities

- Streaming: yes.
- Tools: yes (native `tools`; `tool_choice` `REQUIRED`/`NONE` on Command R7B
  or newer; compat `tools` with `strict`).
- Vision: a "Command A Vision" model exists (rate-limit page); per-model
  support unconfirmed.
- JSON / structured output: yes (`response_format` with JSON schema; native:
  not combinable with `documents` or `tools`).
- Reasoning: native `thinking: {type: enabled|disabled, token_budget}`,
  on by default for supported models; compat `reasoning_effort` none/high.
- Embeddings: yes (native and compat).
- Rerank: yes (native only).

## Pricing and free tier

- Pricing: https://cohere.com/pricing (checked 2026-12-18). It shows legacy
  per-1M-token rates for older Command models and per-"search unit" rerank
  pricing; current Command/Embed prices were not listed in the fetched text
  (unconfirmed). Production is pay-as-you-go, billed monthly or when the
  outstanding balance reaches $250.
- Free: "API calls made from a Trial API key are free"; trial keys "are rate
  limited and are not permitted to be used for production or commercial
  purposes" (https://cohere.com/pricing). "Trial keys (and prod keys on newer
  Chat model variants) are limited to 1,000 API calls a month"
  (https://docs.cohere.com/docs/rate-limits). Not a permanent guarantee.

## Rate limits and usage info

From https://docs.cohere.com/docs/rate-limits (checked 2026-12-18):

- Chat (Command A, R+, R, R7B...): 20 req/min trial, 500 req/min production.
  Newer variants (Command A+, Reasoning, Translate, Vision): 20/min trial,
  production via sales. Embed 2,000 inputs/min; Rerank 10/min trial, 1,000/min
  production; default 500/min.
- Monthly: 1,000 calls/month on trial keys (and on production keys for newer
  Chat variants).
- Rate-limit headers: not documented (unconfirmed).
- Usage / balance API: none found (unconfirmed). Native responses carry
  `usage.billed_units` (`input_tokens`, `output_tokens`, `search_units`,
  `classifications`) and `usage.tokens`, `cached_tokens`
  (https://docs.cohere.com/reference/chat).

Errors (https://docs.cohere.com/reference/errors, checked 2026-12-18):

| Status | Meaning / example |
|---|---|
| 400 | invalid request |
| 401 | key missing, invalid or **expired** ("Your API key has expired. Please create a production key...") |
| 402 | billing limit reached ("Please add or update your payment method") |
| 404 | model not found |
| 429 | rate limit, e.g. "You are using a Trial key, which is limited to 40 API calls / minute", "trial token rate limit exceeded, limit is 100000 tokens per minute" |
| 499 | request cancelled |
| 500 | server error |

The error for the 1,000-calls-per-month trial cap is not documented
(unconfirmed; likely 429).

## Status page

https://status.cohere.com (per-model components such as `embed-v4.0`,
`rerank-v4.0-pro`; no feed link visible) (checked 2026-12-18).

## SDK

Python `cohere`, TypeScript `cohere-ai`, Go `github.com/cohere-ai/cohere-go/v2`,
Java (`com.cohere.api` namespace)
(https://docs.cohere.com/docs/cohere-works-everywhere, checked 2026-12-18).

## Integration notes for AmericanAI

- Chat through `openai_compat`: yes, but:
  - **Discovery will not work** against the compat base URL (no `/models`
    documented). Add a small native discovery call:
    `GET https://api.cohere.com/v1/models?endpoint=chat&page_size=1000` with
    the same Bearer key, map `name` -> id, `context_length` -> context
    window, skip `is_deprecated`. Parse `models` (not `data`).
  - Do not send `n`, `parallel_tool_calls`, or `reasoning_effort` values
    other than `none`/`high`.
  - Streaming usage may be absent; record tokens as unknown if so.
- Rerank and native embeddings need a native adapter (AmericanAI has neither
  today).
- Warn users with trial keys: free but 1,000 calls/month and not for
  commercial use. AmericanAI cannot tell trial from production by key
  (unconfirmed); 401 "expired ... create a production key" hints at trial
  expiry.
- Recommended FailureClass mapping:
  - 429 mentioning "Trial key" or "trial token" per-minute -> `RateLimited` ->
    **Transient**. If a monthly cap message appears (wording unconfirmed) ->
    `QuotaExhausted` -> **AccountUnavailable**.
  - 402 -> **AccountUnavailable** (already handled).
  - 401 -> **AccountUnavailable**.
  - 404 -> **ModelIncompatible**.
  - 499 -> **Transient**; 500 -> **Transient**; 400 -> **Fatal**.
