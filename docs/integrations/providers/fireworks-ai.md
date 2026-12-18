# Fireworks AI

## Summary

Fireworks AI serves open-weight models serverless and on dedicated deployments, through an OpenAI-compatible inference API at `https://api.fireworks.ai/inference/v1`. AmericanAI already has `ProviderKind::Fireworks` with that URL.

Points to know:
- Model discovery is a separate, account-scoped control-plane API. An OpenAI-style `GET /inference/v1/models` is not documented.
- If the prompt is too long, Fireworks **silently truncates `max_tokens`** by default instead of returning an error.
- Billing is prepaid credits.
- There is an HTTP API for usage and cost, but none for the balance.

Every fact below was checked on 2026-12-18 against the URL given next to it.

## Authentication

- Bearer token: `Authorization: Bearer <API_KEY>`. Source: https://docs.fireworks.ai/api-reference/post-chatcompletions.md, https://docs.fireworks.ai/api-reference/list-models.md (checked 2026-12-18)
- Key prefix or format: unconfirmed.
- OAuth: none documented for API use.

## Base URL and endpoints

Inference base URL: `https://api.fireworks.ai/inference/v1`. Control plane: `https://api.fireworks.ai/v1`. Source: https://docs.fireworks.ai/tools-sdks/openai-compatibility, https://docs.fireworks.ai/api-reference/list-models.md (checked 2026-12-18)

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /inference/v1/chat/completions` | https://docs.fireworks.ai/api-reference/post-chatcompletions.md |
| Streaming | the same endpoint with `stream: true` (SSE, ends `data: [DONE]`) | https://docs.fireworks.ai/api-reference/post-chatcompletions.md |
| Models list | `GET https://api.fireworks.ai/v1/accounts/{account_id}/models`. For public serverless models: `GET https://api.fireworks.ai/v1/accounts/fireworks/models?filter=supports_serverless%3Dtrue` | https://docs.fireworks.ai/api-reference/list-models.md, https://docs.fireworks.ai/faq-new/models-inference/how-to-check-if-a-model-is-available-on-serverless |
| OpenAI-style `GET /inference/v1/models` | unconfirmed (not documented) | https://docs.fireworks.ai/tools-sdks/openai-compatibility |
| Embeddings | `POST /inference/v1/embeddings` | https://docs.fireworks.ai/api-reference/creates-an-embedding-vector-representing-the-input-text.md |
| Rerank | `POST /inference/v1/rerank` | https://docs.fireworks.ai/api-reference/rerank-documents.md |

## OpenAI compatibility

Partial (close to full for chat).

- Model IDs look like `accounts/fireworks/models/<name>`. Source: https://docs.fireworks.ai/tools-sdks/openai-compatibility (checked 2026-12-18)
- `context_length_exceeded_behavior` defaults to `truncate`, which lowers `max_tokens`. OpenAI returns an error instead. Set it to `error` for OpenAI behaviour. Source: same page (checked 2026-12-18)
- Streaming includes `usage` in the final chunk by default; opt out with `stream_options.include_usage: false`. Source: https://docs.fireworks.ai/api-reference/post-chatcompletions.md (checked 2026-12-18)
- Extras:
  - `response_format` type `grammar`.
  - `tool_choice` value `allowed_tools`.
  - `reasoning_effort` accepts a level, a boolean or an integer.
  - `reasoning_content` appears on messages and on stream deltas.
  - `prompt_cache_key`.
  - Source: https://docs.fireworks.ai/api-reference/post-chatcompletions.md (checked 2026-12-18)

## Model discovery

The documented list endpoint is account-scoped: `GET /v1/accounts/{account_id}/models`. Source: https://docs.fireworks.ai/api-reference/list-models.md (checked 2026-12-18)

- It pages with `pageSize` (max 200) and `pageToken`, and supports `filter`.
- It returns `models[]`, `nextPageToken` and `totalSize`.
- Per model: `contextLength`, `supportsTools`, `supportsImageInput`, `state` and `kind` (for example `EMBEDDING_MODEL`).
- Pricing: no direct field. `serverlessModes[].skuInfos` "is only populated by ListServerlessModels"; that operation was not found in the docs (unconfirmed).

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes, with usage by default | https://docs.fireworks.ai/api-reference/post-chatcompletions.md |
| Tools | yes: function tools; `tool_choice` `auto`, `none`, `required`/`any`, a named function, or `allowed_tools` | same |
| Vision | yes, per model (`supportsImageInput`) | https://docs.fireworks.ai/api-reference/list-models.md |
| JSON / structured output | yes: `json_object`, `json_schema`, `grammar` | https://docs.fireworks.ai/api-reference/post-chatcompletions.md |
| Reasoning | yes: `reasoning_effort` or a `thinking` object; output in `reasoning_content` | same |
| Embeddings | yes | https://docs.fireworks.ai/api-reference/creates-an-embedding-vector-representing-the-input-text.md |
| Rerank | yes | https://docs.fireworks.ai/api-reference/rerank-documents.md |

## Pricing and free tier

- Serverless prices per 1M tokens: https://docs.fireworks.ai/serverless/pricing.md (checked 2026-12-18)
  - Headline models are listed individually, with Standard, Priority and Spot prices.
  - Other models are priced by size tier. For example, under 4B parameters costs $0.10 per 1M tokens and 4B–16B costs $0.20.
- Billing is prepaid credits. At zero balance without Auto Reload, "usage pauses until you add credits". Source: https://docs.fireworks.ai/faq-new/billing-pricing/how-does-billing-and-credit-usage-work.md (checked 2026-12-18)
- Starter credit: the FAQ refers to a "$1 credit". When it runs out without a payment method on file, the account is suspended until you add one. Amount and eligibility otherwise unconfirmed. Source: https://docs.fireworks.ai/faq-new/billing-pricing/what-happens-when-i-finish-my-1-dollar-credit.md (checked 2026-12-18)
- Without a payment method or credits the account limit is 10 RPM. Source: https://docs.fireworks.ai/guides/quotas_usage/rate-limits (checked 2026-12-18)
- No permanent free tier is documented.

## Rate limits and usage info

- Account request limits: 10 RPM without a payment method or credits; up to 6,000 RPM with them. Source: https://docs.fireworks.ai/guides/quotas_usage/rate-limits (checked 2026-12-18)
- Per-model serverless TPM limits are adaptive. They start at a default, grow by 25% under load, and reset after 72 hours idle. Source: https://docs.fireworks.ai/serverless/rate-limits.md (checked 2026-12-18)
- Response headers (TPM values; not on every response). Source: https://docs.fireworks.ai/serverless/rate-limits.md (checked 2026-12-18)
  - `X-Ratelimit-Limit-Tokens-Prompt`
  - `X-Ratelimit-Limit-Tokens-Uncached-Prompt`
  - `X-Ratelimit-Limit-Tokens-Generated`
  - `X-Ratelimit-Limit-Tokens-Cache-Adjusted-Prompt`
  - `Retry-After` on 429: honour it.
- Monthly spend limits pause all API requests at 100%. Source: https://docs.fireworks.ai/guides/quotas_usage/rate-limits (checked 2026-12-18)
- Usage and cost API, with base `https://api.fireworks.ai` and Bearer auth. Source: https://docs.fireworks.ai/accounts/exporting-usage-and-costs.md (checked 2026-12-18)
  - `GET /v1/accounts/{account_id}/billingUsage`: quantities.
  - `GET /v1/accounts/{account_id}/billing/summary`: dollar line items.
  - `POST /v1/accounts/{account_id}/usageCosts:query`: grouped by hour, day, model, API key and more.
  - No balance endpoint is documented.
- Error codes. Source: https://docs.fireworks.ai/guides/inference-error-codes.md (checked 2026-12-18), unless another URL is given.
  - Rate limit: **429** (serverless rate or TPM limit, or a saturated deployment). **503** means load shed even under the limit. Source: https://docs.fireworks.ai/serverless/rate-limits.md (checked 2026-12-18)
  - Quota: **402** (not on a paid plan, or over usage limits).
  - Account suspended: **412**.
  - Auth: **401**, and **403** (usually a wrong key).
  - Outage: **500**, **502**, **503**, **504**, **520**.
  - Other: 400, 404 (unknown model or not deployed), 405, 408, 413.

## Status page

https://status.fireworks.ai. Serverless components are listed per model. It is not linked from the docs pages checked, so its official status is unconfirmed. Checked 2026-12-18.

## SDK

Python `fireworks-ai` (`pip install --upgrade fireworks-ai`). No official JS SDK is mentioned; use the OpenAI SDK against the inference base URL. Source: https://docs.fireworks.ai/tools-sdks/python-sdk.md, https://docs.fireworks.ai/tools-sdks/openai-compatibility (checked 2026-12-18)

## Integration notes for AmericanAI

- **Chat and streaming:** reuse `openai_compat`.
- **Discovery:** needs a small native piece. `{base}/models` is not documented. Call `https://api.fireworks.ai/v1/accounts/fireworks/models?filter=supports_serverless=true` and follow `nextPageToken`. Map `contextLength` → `context_window`, `supportsTools` → tools and `supportsImageInput` → vision. Prices are not available from the API.
- **Request encoding:** send `context_length_exceeded_behavior: "error"` so oversized prompts fail visibly instead of being silently truncated.
- **FailureClass mapping:**
  - 402 → QuotaExhausted → AccountUnavailable.
  - 412 → AccountUnavailable. **Gap:** this currently maps to InvalidRequest (Fatal).
  - 401/403 → Auth → AccountUnavailable.
  - 429 → RateLimited → Transient (honour `Retry-After`).
  - 503/502/504/520/500 → Server → Transient.
  - 404 → ModelNotFound.
  - 413 → ContextTooLong.
