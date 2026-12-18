# AI/ML API

## Summary

AI/ML API (aimlapi.com) is an aggregator: one key and one prepaid balance give
access to "1500+" third-party models (chat, image, video, audio, embeddings,
OCR) through an OpenAI-compatible base URL. Anthropic Messages and OpenAI
Responses formats are also offered. Status: **active**.

- Quickstart: https://docs.aimlapi.com/quickstart/simple-model (checked 2026-12-18)
- Docs index: https://docs.aimlapi.com/llms.txt (checked 2026-12-18)

## Authentication

- Header: `Authorization: Bearer <AIMLAPI_KEY>`. Keys are created at
  https://aimlapi.com/app/keys and shown only once. All keys of an account
  share one balance. "API keys from third-party organizations cannot be used
  with our API." Source: https://docs.aimlapi.com/quickstart/simple-model
  (checked 2026-12-18)
- The key prefix/format is not documented: **unconfirmed**.
- OAuth: the docs describe an MCP server for MCP clients (Claude Desktop,
  Cursor and others) that connects "over OAuth, with no API key to copy".
  Source: https://docs.aimlapi.com/quickstart/mcp (checked 2026-12-18). That
  is for MCP use, not for the REST inference API; for AmericanAI use the API
  key.

## Base URL and endpoints

Base URL: `https://api.aimlapi.com/v1`. Source:
https://docs.aimlapi.com/quickstart/supported-sdks (checked 2026-12-18)

| Purpose | Method and URL | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST https://api.aimlapi.com/v1/chat/completions` | https://docs.aimlapi.com/quickstart/simple-model |
| Streaming | same, `stream: true`; `stream_options.include_usage` appears in model schemas | https://docs.aimlapi.com/capabilities/streaming-mode ; e.g. https://docs.aimlapi.com/api-references/text-models-llm/openai/gpt-5-5 |
| Models list | `GET https://api.aimlapi.com/v1/models` (**no key required**) | https://docs.aimlapi.com/api-references/service-endpoints/complete-model-list |
| Single model | `GET https://api.aimlapi.com/model/{id}` (singular, not under `/v1`) | same |
| Deprecations | `GET https://api.aimlapi.com/v1/models/deprecations` | https://docs.aimlapi.com/api-references/service-endpoints/model-deprecations |
| Embeddings | `POST https://api.aimlapi.com/v1/embeddings` | https://docs.aimlapi.com/api-references/embedding-models |
| Rerank | not documented: **unconfirmed / probably not offered** | GitBook docs Q&A, checked 2026-12-18 |
| Balance | `GET https://api.aimlapi.com/v2/billing` (+ `/v2/billing/detail`, `/v2/billing/transactions`) | https://docs.aimlapi.com/api-references/service-endpoints/account-balance |
| Key usage | `GET /v2/usage`, `/v2/usage/detail`; per-request logs `GET /v2/logs` | https://docs.aimlapi.com/api-references/service-endpoints/api-key-usage ; https://docs.aimlapi.com/api-references/service-endpoints/usage-logs |

## OpenAI compatibility

**Partial; varies by model.** The OpenAI SDK works with
`base_url=https://api.aimlapi.com/v1`. Source:
https://docs.aimlapi.com/quickstart/supported-sdks (checked 2026-12-18)

Differences:
- Model ids are vendor-namespaced (`openai/gpt-4o`), with aliases (`gpt-4o`).
- Supported parameters are documented **per model**, and requests are
  validated against them. For example, a 400 reads "Unsupported value:
  'messages[0].role' does not support 'system' with this model". Source:
  https://docs.aimlapi.com/errors-and-messages/errors-with-status-code-4xx
  (checked 2026-12-18)
- The error body shape is **not** OpenAI's: `{message, path, requestId,
  statusCode, timestamp}`. Source:
  https://docs.aimlapi.com/errors-and-messages/general-info (checked 2026-12-18)
- `/v1/models` is not OpenAI-shaped beyond `data[].id` (see below).

## Model discovery

Yes, and rich, but **public and non-standard**. `GET /v1/models` requires no
API key. It returns all models of every type, each with `id`, `aliases`,
`type` (for example `openai/chat-completions`), `tags` and `info`. The `info`
object carries `name`, `developer`, `contextLength`, `outputMax`, `cutoffAt`
and docs links. Optional `?include=pricing,modalities,capabilities` (or
`all`) adds:

- `modalities.input` / `modalities.output`
- `capabilities[]`, for example `tools`, `parallel_tool_calls`, `streaming`,
  `structured_output`, `vision`, `file_input`
- `pricing`, of the form `{kind, currency, units:[{name, measure, price,
  per}]}`. `per` varies (1000000, 1000, 1) and must be read together with
  `price`.

Filters: `type=openai/chat-completions`, `capabilities=...`,
`input_modalities=...`. The response supports ETag / `If-None-Match`.
Source: https://docs.aimlapi.com/api-references/service-endpoints/complete-model-list
(checked 2026-12-18)

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes | https://docs.aimlapi.com/capabilities/streaming-mode |
| Tools | yes, per model | https://docs.aimlapi.com/capabilities/function-calling |
| Vision | yes, per model | https://docs.aimlapi.com/capabilities/image-to-text-vision |
| Structured output | `response_format` `json_schema`, per model | model schema pages, e.g. https://docs.aimlapi.com/api-references/text-models-llm/openai/gpt-5-5 |
| Reasoning | `reasoning_effort` on some models; whether reasoning text is returned is not specified (**unconfirmed**) | same |
| Embeddings | yes | https://docs.aimlapi.com/api-references/embedding-models |
| Rerank | not documented | — |

## Pricing and free tier

- Prices are machine-readable via `GET /v1/models?include=pricing` (USD).
  Source: complete-model-list page above (checked 2026-12-18).
- **Free tier: "The Free Tier is currently paused."** Source:
  https://docs.aimlapi.com/faq/free-tier (checked 2026-12-18)
- Sandbox mode is free. It "returns answers in the live response format
  without calling a model and without charging your balance", with a limit of
  60 requests per minute and 1,000 per UTC day. It is useful for testing, not
  for real use. Source: https://docs.aimlapi.com/capabilities/sandbox-mode
  (checked 2026-12-18)
- Failed requests are never charged. Source:
  https://docs.aimlapi.com/api-references/service-endpoints/account-balance
  (checked 2026-12-18)

## Rate limits and usage info

- 429 means "Too Many Requests". No numeric limit for general inference is
  documented, and `Retry-After` is documented only for realtime, sandbox and
  batch limits, not as a guarantee on every inference 429 (**unconfirmed** for
  chat). Source: https://docs.aimlapi.com/errors-and-messages/errors-with-status-code-4xx
  and the GitBook docs Q&A (checked 2026-12-18).
- Balance: `GET /v2/billing` (balance in USD). The ledger is
  `GET /v2/billing/transactions`. `GET /v1/billing/balance` is legacy and
  scheduled for deprecation. Source:
  https://docs.aimlapi.com/api-references/service-endpoints/account-balance
  (checked 2026-12-18)
- Usage per key: `/v2/usage`; per request: `/v2/logs`. The response header
  `x-inference-id` links a request to the logs. Same source.

Error messages (https://docs.aimlapi.com/errors-and-messages/errors-with-status-code-4xx, checked 2026-12-18):

| HTTP | Message | Meaning |
|---|---|---|
| 400 | "Body validation error!" / "Unsupported value: ..." | bad or unsupported parameter for this model |
| 401 | "This request requires a valid API key..." | auth |
| **403** | "You've run out of credits. Please top up your balance..." | **credit exhausted** |
| 403 | "Usage policy restriction: …" | content/policy block |
| 404 | — | unknown endpoint or model |
| 429 | "Too Many Requests" | rate limit |
| 500/502/503/504 | — | AI/ML API or upstream provider failure; retry later |

## Status page

`https://status.aimlapi.com` serves a page titled "AI/ML API Status" (checked
2026-12-18). It is not linked from the docs (the docs Q&A says none is
documented): **unconfirmed as official**.

## SDK

The OpenAI SDK (Python, JavaScript) is the documented route. There is also an
`aimlapi` CLI for coding agents and an official `langchain-aimlapi` package.
Sources: https://docs.aimlapi.com/quickstart/supported-sdks,
https://docs.aimlapi.com/integrations/langchain (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** `openai_compat` for chat, base `https://api.aimlapi.com/v1`.
- **Discovery needs special handling:**
  1. `/v1/models` is **public**, so it no longer works as a connection test.
     A wrong key would "connect" successfully. Make the connection test an
     authenticated call such as `GET /v2/billing`.
  2. Request `/v1/models?type=openai/chat-completions&include=pricing,capabilities,modalities`.
     Otherwise 1500+ image, video and audio models appear as chat models.
  3. `parse_model` does not read `info.contextLength`, `info.outputMax`,
     `capabilities[]` (a flat array), `modalities.input` or the
     `pricing.units[]` shape. A small vendor branch is needed. Convert a price
     only when `units[].name == "token"` and `per` is known, and keep input
     and output separate by `measure`. Otherwise leave pricing empty.
- **Error classification:** credits exhausted is **HTTP 403** with "run out of
  credits", which `from_http` classes as `Auth`. Both are AccountUnavailable,
  but match "run out of credits" to report QuotaExhausted. 403 "Usage policy
  restriction" is a per-request content block; it should be `Fatal`, not mark
  the account unhealthy.
- Recommended `FailureClass`: 401 → AccountUnavailable; 403 credits →
  AccountUnavailable (QuotaExhausted); 403 usage policy → Fatal; 404 →
  ModelIncompatible; 400 "Unsupported value" → ModelIncompatible (another
  model may accept the request); other 400 → Fatal; 429 → Transient; 5xx →
  Transient.
- The non-OpenAI error body (`message` at top level) means error text
  extraction must not assume `error.message`.
