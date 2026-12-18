# Novita AI

## Summary

Novita AI hosts open-weight LLMs behind an OpenAI-compatible API, alongside
image, video, audio, GPU and sandbox products that are not relevant here.
Billing is prepaid, per token. Status: **active**.

- LLM guide: https://docs.novita.ai/guides/llm-api (checked 2026-12-18)
- Docs index: https://docs.novita.ai/llms.txt (checked 2026-12-18)

## Authentication

- Header: `Authorization: Bearer <API Key>`. Source:
  https://docs.novita.ai/guides/llm-api-keys (checked 2026-12-18)
- Keys are created in the Novita console (Key Management). The docs mention
  per-key expiry and per-key model/network access policies. They give no
  documented key prefix or format: **unconfirmed**.
- No OAuth for API use is documented.

## Base URL and endpoints

The docs give the OpenAI-compatible base as `https://api.novita.ai/openai`, and
the example requests use `https://api.novita.ai/openai/v1/...`. For our
adapter, which appends `/chat/completions` and `/models` to the base URL, the
documented paths mean the base should be **`https://api.novita.ai/openai/v1`**.

| Purpose | Method and URL | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST https://api.novita.ai/openai/v1/chat/completions` | https://docs.novita.ai/guides/llm-api-keys |
| Streaming | same endpoint, `"stream": true` (SSE) | https://docs.novita.ai/guides/llm-api |
| Completions (legacy) | `POST https://api.novita.ai/openai/v1/completions` | https://docs.novita.ai/guides/llm-api |
| Models list | `GET https://api.novita.ai/openai/v1/models` | path from the docs navigation on https://docs.novita.ai/api-reference/model-apis-llm-list-models |
| Retrieve model | `GET https://api.novita.ai/openai/v1/models/{model}` | https://docs.novita.ai/api-reference/model-apis-llm-retrieve-model |
| Embeddings | `POST https://api.novita.ai/openai/v1/embeddings` (model enum: `baai/bge-m3`) | https://docs.novita.ai/api-reference/model-apis-llm-create-embeddings |
| Rerank | `POST https://api.novita.ai/openai/v1/rerank` (`model`, `query`, `documents`, optional `top_n`) | https://docs.novita.ai/api-reference/model-apis-llm-create-rerank |
| Balance | `GET https://api.novita.ai/openapi/v1/billing/balance/detail` | https://docs.novita.ai/api-reference/basic-get-user-balance |

The reference pages do not print the method and path in their body text. The
`/openai/v1/...` paths above are the ones linked in the docs site navigation
and used in the curl examples.

## OpenAI compatibility

**Mostly full, with additions.** The docs say: "if you already use OpenAI's
ChatCompletion or Completion API, you can switch by setting the base URL ...
and updating the model name". The examples use the OpenAI SDK.
https://docs.novita.ai/guides/llm-api (checked 2026-12-18)

Differences and extensions documented on the chat reference
(https://docs.novita.ai/api-reference/model-apis-llm-create-chat-completion,
checked 2026-12-18):
- Extra sampling parameters: `top_k`, `repetition_penalty`.
- Reasoning: `separate_reasoning` (boolean) returns the chain of thought in
  `reasoning_content` and not inside `content`. A thinking toggle exists for
  hybrid models only.
- Content parts may include image, video and audio, depending on the model.
- Model ids are namespaced, for example `deepseek/deepseek-v4.1-flash`.
- `stream_options.include_usage` is not mentioned on the pages fetched:
  **unconfirmed**.

## Model discovery

Yes. `GET /openai/v1/models` returns `{"data":[...]}`. Each entry has these
fields (https://docs.novita.ai/api-reference/model-apis-llm-list-models,
checked 2026-12-18):

| Field | Meaning |
|---|---|
| `id`, `object`, `created` | standard |
| `title`, `description` | display text |
| `context_size` | maximum context (integer) |
| `input_token_price_per_m`, `output_token_price_per_m` | price per million tokens (integer) |

- The docs do not state the unit of the price integers. The example shows
  `3000` and `12000`. Novita's balance API uses 1/10000 USD, which would make
  these $0.30 and $1.20 per million, but that is an inference: **unconfirmed**.
- No modality, tool-support or reasoning flags are returned.

## Capabilities

All sources checked 2026-12-18.

| Capability | Status | Source |
|---|---|---|
| Streaming | yes | https://docs.novita.ai/guides/llm-api |
| Tools / function calling | yes (`tools`, functions only) | https://docs.novita.ai/guides/llm-function-calling |
| Vision | yes, per model (`image_url` content parts) | https://docs.novita.ai/guides/llm-vision |
| JSON / structured output | `response_format` with `json_object` and `json_schema` | https://docs.novita.ai/guides/llm-structured-outputs |
| Reasoning | yes, `reasoning_content` with `separate_reasoning` | https://docs.novita.ai/guides/llm-reasoning |
| Embeddings | yes (`baai/bge-m3`) | https://docs.novita.ai/api-reference/model-apis-llm-create-embeddings |
| Rerank | yes | https://docs.novita.ai/api-reference/model-apis-llm-create-rerank |

Per-model support for tools and vision is not reported by the models endpoint.

## Pricing and free tier

- Billing is per input and output token, and rates vary by model. Official
  prices: https://novita.ai/pricing. The billing guide is
  https://docs.novita.ai/guides/llm-billing (checked 2026-12-18).
- Errors 400/401/403/429/500/503/504 are not charged. 200 is charged, and so
  is **499 (client disconnected)**: tokens already generated are billed even if
  the client aborts a stream. Same source.
- Free credit: the quickstart says only that new users should "confirm
  available credit". Third-party sites report vouchers of $0.50 or $10. No
  official amount or expiry was found: **unconfirmed**. Source:
  https://docs.novita.ai/guides/quickstart (checked 2026-12-18)

## Rate limits and usage info

- Limits are per model in RPM and TPM, by account tier T1 to T5. The tier
  depends on monthly top-ups over the last 3 calendar months. On overrun the
  API returns `429` "with a rate limit exceeded message in the body". Source:
  https://docs.novita.ai/guides/llm-rate-limits (checked 2026-12-18)
- Rate-limit response headers: none documented (**unconfirmed**).
- Balance API: `GET https://api.novita.ai/openapi/v1/billing/balance/detail`,
  Bearer auth. It returns string amounts in units of 1/10000 USD:
  `availableBalance`, `cashBalance`, `creditLimit`, `pendingCharges`,
  `outstandingInvoices`. Source:
  https://docs.novita.ai/api-reference/basic-get-user-balance (checked 2026-12-18)
- Monthly bill API: https://docs.novita.ai/api-reference/basic-query-monthly-bill (checked 2026-12-18)

LLM error codes (https://docs.novita.ai/api-reference/basic-error-code, checked 2026-12-18):

| Situation | HTTP | Code |
|---|---|---|
| Missing key | 403 | `INVALID_API_KEY` ("API Key not provided") |
| Auth failed | 401 | `FAILED_TO_AUTH` |
| **Insufficient balance** | **403** | `NOT_ENOUGH_BALANCE` |
| Request rate | 429 | `RATE_LIMIT_EXCEEDED` |
| Token rate | 429 | `TOKEN_LIMIT_EXCEEDED` |
| Outage | 503 | `SERVICE_NOT_AVAILABLE` |

## Status page

`https://status.novita.ai` answers with a Better Stack-hosted status page
(checked 2026-12-18). It is not linked from the docs index, so whether it is
official is **unconfirmed**.

## SDK

The docs use the official OpenAI SDKs with a custom `base_url`. Novita also
publishes a `novita-sandbox` SDK, but it is for the sandbox product, not LLMs.
https://docs.novita.ai/llms.txt (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** reuse `openai_compat` with base URL
  `https://api.novita.ai/openai/v1`. Chat, streaming, tools and the model list
  follow the OpenAI shapes.
- **Model metadata gap:** `parse_model` reads `context_length` and
  `pricing.{prompt,completion}`. Novita uses `context_size` and
  `input_token_price_per_m`/`output_token_price_per_m`, so context and price
  would be lost. Add `context_size` to the context-key list. Map prices only
  once the unit is confirmed; until then leave pricing empty. Never guess.
- **Error classification:** insufficient balance is HTTP 403
  `NOT_ENOUGH_BALANCE`. `from_http` maps every 403 to `Auth`. Both map to
  `AccountUnavailable`, so failover works, but the account health message will
  say "auth". Match `NOT_ENOUGH_BALANCE` in the body to report
  `QuotaExhausted`.
- **Cancellation:** aborted streams are billed (499). Cost records should still
  count the usage received before the abort.
- Recommended `FailureClass` mapping:
  - 401 `FAILED_TO_AUTH`, 403 `INVALID_API_KEY`: `AccountUnavailable` (Auth)
  - 403 `NOT_ENOUGH_BALANCE`: `AccountUnavailable` (QuotaExhausted)
  - 429 `RATE_LIMIT_EXCEEDED` / `TOKEN_LIMIT_EXCEEDED`: `Transient`
  - 503 / 500 / 504: `Transient`
  - 400: `Fatal`, unless the body names the context length (`ModelIncompatible`)
- Optional balance display: the balance endpoint uses the same key.
