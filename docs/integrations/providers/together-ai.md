# Together AI

## Summary

Together AI hosts many open-weight models through a serverless, OpenAI-compatible API. It also offers dedicated endpoints, fine-tuning and batch processing. AmericanAI already has `ProviderKind::Together` with `https://api.together.xyz/v1`. The current docs use **`https://api.together.ai/v1`** instead. Billing is prepaid, a first purchase of at least $15 is required before inference works, and a zero balance returns 402.

Every fact below was checked on 2026-12-18 against the URL given next to it.

## Authentication

- Bearer token: `Authorization: Bearer $TOGETHER_API_KEY`. Source: https://docs.together.ai/reference/chat-completions.md (checked 2026-12-18)
- Keys come from the project's API keys page in the Together console. Source: https://docs.together.ai/docs/openai-api-compatibility (checked 2026-12-18)
- Key prefix or format: unconfirmed.
- OAuth: none documented for inference.

## Base URL and endpoints

- Base URL: `https://api.together.ai/v1`.
- US-only processing: `https://us-api.together.ai/v1`, on select models, at 1.25× the price.
- Sources: https://docs.together.ai/docs/openai-api-compatibility, https://docs.together.ai/openapi.yaml (server `https://api.together.ai`) (checked 2026-12-18)
- Our catalogue's `api.together.xyz` host is not mentioned in the current docs (unconfirmed whether it still works).

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` | https://docs.together.ai/reference/chat-completions.md |
| Streaming | the same endpoint with `stream: true` (SSE, ends `data: [DONE]`) | https://docs.together.ai/reference/chat-completions.md |
| Models list | `GET /v1/models`; listed as supported ("Model listing", `models.list`) | https://docs.together.ai/docs/openai-api-compatibility |
| Embeddings | `POST /v1/embeddings` exists, but there are no serverless embedding models (dedicated endpoints only) | https://docs.together.ai/openapi.yaml, https://docs.together.ai/docs/openai-api-compatibility |
| Rerank | `POST /v1/rerank`, on dedicated inference only | https://docs.together.ai/reference/rerank.md |

## OpenAI compatibility

Partial. Source: https://docs.together.ai/docs/openai-api-compatibility (checked 2026-12-18)

- Model IDs are namespaced, for example `zai-org/GLM-5.3-Flash`. OpenAI names return 404.
- `n` is not supported on every model, and `logit_bias` is unsupported on most.
- `service_tier`, `store`, `metadata` and `prediction` are accepted but ignored. `seed` is best-effort.
- `reasoning_effort` works only on GPT-OSS. Reasoning is returned in `reasoning` or `reasoning_content`, depending on the model.
- `usage` counts can appear in different places depending on the model. Read both the flat fields and the `*_details` fields.
- Error `type` and `code` values are Together-specific. Match on HTTP status instead.
- Not supported: image generation (`images.generate`), moderations, Assistants, and the OpenAI-shaped fine-tuning and batch APIs.
- Extra request field `context_length_exceeded_behavior`: `error` (default) or `truncate`. Source: https://docs.together.ai/reference/chat-completions.md (checked 2026-12-18)

## Model discovery

- `GET /v1/models` is supported. Source: https://docs.together.ai/docs/openai-api-compatibility (checked 2026-12-18)
- Response shape: unconfirmed. A `/v1/models` path was not found in the current `openapi.yaml`, and the "Available models" page is a human-readable catalogue, not a schema. Source: https://docs.together.ai/openapi.yaml, https://docs.together.ai/reference/models (checked 2026-12-18)
- The catalogue lists context length, input, cached-input and output pricing, quantization, function calling and structured outputs per model. That suggests similar metadata exists, but the API fields are unconfirmed. Source: https://docs.together.ai/reference/models (checked 2026-12-18)
- Our parser's assumption (a bare array, `context_length`, `pricing.input`/`output` in USD per 1M tokens) predates this check. Treat it as unconfirmed and verify it against a live response.

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes; streaming chunks include `usage` | https://docs.together.ai/reference/chat-completions.md |
| Tools | yes: `tools` (function only), `tool_choice` | https://docs.together.ai/reference/chat-completions.md |
| Vision | yes: `image_url` inputs on vision models (`detail` is ignored) | https://docs.together.ai/docs/openai-api-compatibility |
| JSON / structured output | yes: `response_format` `json_schema` or `json_object` | https://docs.together.ai/reference/chat-completions.md |
| Reasoning | yes: `reasoning: {enabled}` and `reasoning_effort` | https://docs.together.ai/reference/chat-completions.md |
| Embeddings | dedicated endpoints only | https://docs.together.ai/docs/openai-api-compatibility |
| Rerank | dedicated endpoints only | https://docs.together.ai/reference/rerank.md |

## Pricing and free tier

- Per-model prices are in the catalogue: https://docs.together.ai/reference/models (checked 2026-12-18)
- Billing is prepaid per organization, with credits shared across projects. Source: https://docs.together.ai/docs/administration/billing.md (checked 2026-12-18)
- New organizations start on the **Limited** tier. Until a first credit purchase of at least $15 they can't run inference or create API keys. Promotional free credits do not count as that purchase. Source: https://docs.together.ai/docs/administration/billing.md, https://docs.together.ai/docs/administration/credits.md (checked 2026-12-18)
- No free tier or free trial is documented.

## Rate limits and usage info

- Rate limiting happens mainly during high demand or bursts. Some models have custom limits. Enterprise and Scale contracts keep their purchased limits. Source: https://docs.together.ai/docs/serverless/rate-limits.md (checked 2026-12-18)
- Rate-limit response headers: unconfirmed; none are documented on these pages.
- Usage or balance API: **none**. The docs say: "The API and the CLI don't return your credit balance." Source: https://docs.together.ai/docs/administration/credits.md (checked 2026-12-18)
- Error codes. Source: https://docs.together.ai/docs/error-codes (checked 2026-12-18)
  - Rate limit: **429** (also used when a dedicated deployment would exceed its GPU quota).
  - Quota: **402** when the balance reaches the spend cut-off ($0 for prepaid accounts). Retrying won't help until credits are added, and the balance can take up to 5 minutes to update.
  - Auth: **401**.
  - Access: **403** (plan doesn't include the model, card required, or account blocked).
  - Outage: **500**, **503**, **504**, **524**, and **529** ("Overloaded": the model hit its maximum replica count).
  - Other: **400** (including input plus `max_tokens` over the context length), **404**, **413**.

## Status page

https://status.together.ai. Source: https://docs.together.ai/docs/administration/support.md (checked 2026-12-18)

## SDK

- Python: `together` (repository https://github.com/togethercomputer/together-py, which https://docs.together.ai/python-library.md redirects to).
- TypeScript: `together-ai` (from the code samples in https://docs.together.ai/openapi.yaml).
- Checked 2026-12-18.

## Integration notes for AmericanAI

- **Adapter:** keep `openai_compat`. **Change the default base URL to `https://api.together.ai/v1`**, the documented host.
- **Request encoding:** don't send `logit_bias`. Read reasoning from `reasoning` or `reasoning_content`.
- **Discovery:** keep both bare-array and `{data:[...]}` handling, and re-verify the pricing field names against a live response before relying on them for cost.
- **FailureClass mapping:**
  - 402 → QuotaExhausted → AccountUnavailable (already handled).
  - 403 → Auth → AccountUnavailable (this includes "card required" and blocked accounts).
  - 429 → RateLimited → Transient.
  - 529 → RateLimited → Transient (already handled).
  - 500/503/504/524 → Server → Transient.
  - 400 with "context length" → ContextTooLong. Together's 400 for input plus `max_tokens` over the context length should match the existing body check; verify the exact wording live.
  - 404 → ModelNotFound.
