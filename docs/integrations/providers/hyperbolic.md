# Hyperbolic

## Summary

Hyperbolic sells GPU compute (on-demand, spot, reserved, private cloud) and
offers **Hyperbolic Inference**, a per-token, OpenAI-compatible chat API for a
small catalogue of open-weight text and vision models. The inference API was
replaced in 2026:

- The old base URL `https://api.hyperbolic.xyz/v1` is decommissioned and
  returns 404.
- Old-format keys are rejected; only `sk_live_` keys work.
- Image generation, TTS and base-completion models are gone.

Source: https://hyperbolic.ai/docs/inference/overview (checked 2026-12-18).
Status: **active**, on the new API.

## Authentication

- Header: `Authorization: Bearer sk_live_...`. Keys begin with `sk_live_`,
  are created under Settings > API Keys, and are shown once. Source:
  https://hyperbolic.ai/docs/inference/quickstart (checked 2026-12-18)
- Personal keys bill the personal balance; Organization keys bill the shared
  Organization balance. Source:
  https://hyperbolic.ai/docs/inference/overview (checked 2026-12-18)
- No OAuth for inference.

## Base URL and endpoints

Base URL: `https://api.hyperbolic.ai/inference/v1`. Source:
https://hyperbolic.ai/docs/inference/overview (checked 2026-12-18)

| Purpose | Method and URL | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST https://api.hyperbolic.ai/inference/v1/chat/completions` | https://hyperbolic.ai/docs/inference/text-apis |
| Streaming | same, `stream: true`; usage with `stream_options: {"include_usage": true}` | https://hyperbolic.ai/docs/inference/text-apis |
| Models list | `GET https://api.hyperbolic.ai/inference/v1/models` | https://hyperbolic.ai/docs/inference/text-apis |
| Embeddings | not offered (only chat and models are listed as endpoints) | https://hyperbolic.ai/docs/inference/overview |
| Rerank | not offered | same |
| Balance | `GET https://api.hyperbolic.ai/v2/customer/balance` | https://hyperbolic.ai/docs/api-reference/balances/get-the-current-user-or-organization-accounts-balance |

## OpenAI compatibility

**Full for chat completions, but a narrow parameter set.** Per the docs, the
endpoint "follows the OpenAI chat completions format, so most OpenAI-compatible
clients work by changing the base URL and API key". The documented parameters
are `model`, `messages`, `max_tokens`, `temperature`, `top_p`, `stream`,
`stop`, `tools`, `tool_choice` ("auto"), and `response_format`. "Other OpenAI
chat completion parameters are passed to the model, and support for them
depends on the model." Source:
https://hyperbolic.ai/docs/inference/text-apis (checked 2026-12-18)

Differences:
- Reasoning text is returned in `reasoning_content`; some models instead use
  `<think>` tags inside `content`.
- There is a 600 s request limit, and non-streaming requests time out if no
  response starts within about 60 s.
- Error bodies for 401/402/403 are flat `{"code": "...", "message": "..."}`,
  not OpenAI's `{"error": {...}}`. Other errors vary in shape, for example 404
  returns `{"message":"Model not found","type":"Not Found","code":404}`.
  Source: https://hyperbolic.ai/docs/inference/errors (checked 2026-12-18)
- The Pi config example in the quickstart sets `supportsDeveloperRole: false`,
  `supportsReasoningEffort: false` and `maxTokensField: "max_tokens"`. This
  suggests the `developer` role and `reasoning_effort` are not supported, but
  that is not stated as API policy: **unconfirmed**.
  https://hyperbolic.ai/docs/inference/quickstart

## Model discovery

Yes, but minimal. `GET /models` returns only `id`, `object`, `created` and
`owned_by`. There is no context window, price, modality or tool flag. Source:
https://hyperbolic.ai/docs/inference/text-apis (checked 2026-12-18)

Context windows, max output, vision support and prices per model are only in
the docs tables (https://hyperbolic.ai/docs/inference/overview) and on the
dashboard Models page (https://app.hyperbolic.ai/models).

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes | https://hyperbolic.ai/docs/inference/text-apis |
| Tools | yes, confirmed for `glm-5.3-flash` and `glm-5.3`; "support on other models depends on the model" | same |
| Structured output | `response_format` `json_schema` / `json_object`; same model caveat | same |
| Reasoning | yes (`reasoning_content`; thinking counts toward `max_tokens`) | same |
| Vision | five VLMs accept images (base64 data URL, some HTTPS URLs) | https://hyperbolic.ai/docs/inference/overview |
| Embeddings / rerank | no | same |

## Pricing and free tier

- Prices are per million tokens (input, cached input, output) and are listed
  in https://hyperbolic.ai/docs/inference/overview (dated "as of October 21,
  2026") and on https://app.hyperbolic.ai/models (checked 2026-12-18).
- **No free tier.** Personal inference requires a balance of **at least $5**;
  Organization keys require a positive balance. The minimum credit purchase is
  $5. Sources: https://hyperbolic.ai/docs/inference/overview,
  https://hyperbolic.ai/docs/general/billing-payments (checked 2026-12-18)
- Requests that return an error are not charged. Source:
  https://hyperbolic.ai/docs/inference/errors (checked 2026-12-18)

## Rate limits and usage info

- 600 requests per minute per account, shared by all keys. Over the limit the
  API returns `429`. Source: https://hyperbolic.ai/docs/inference/overview
  (checked 2026-12-18)
- Rate-limit headers / `Retry-After`: not documented (**unconfirmed**).
- Balance API: `GET https://api.hyperbolic.ai/v2/customer/balance`, Bearer
  auth. It returns `balanceCents` and `maxOverdraftCents`. The OpenAPI file
  describes the whole platform API; whether an inference `sk_live_` key is
  accepted there is implied but **unconfirmed**. Source:
  https://hyperbolic.ai/docs/api-reference/balances/get-the-current-user-or-organization-accounts-balance
  (checked 2026-12-18)

Error codes (https://hyperbolic.ai/docs/inference/errors, checked 2026-12-18):

| HTTP | `code` | Meaning |
|---|---|---|
| 401 | `api_key_missing`, `api_key_malformed`, `api_key_invalid`, `api_key_revoked`, `legacy_key_unsupported` | auth |
| 402 | `insufficient_balance` | credits exhausted |
| 403 | `inference_requires_pro` | personal balance below the $5 minimum |
| 400 | — | invalid request, including prompt plus `max_tokens` exceeding the context |
| 404 | — | unknown model or wrong URL (also the old API) |
| 429 | — | over 600 RPM |
| 500/502/503/504 | — | temporary outage (503 can also mean the auth check timed out) |

## Status page

`https://status.hyperbolic.ai` serves a status page titled "Hyperbolic"
(checked 2026-12-18). It is not linked from the inference docs: **unconfirmed
as official**.

## SDK

No Hyperbolic inference SDK; the docs use the OpenAI SDK, `requests` and curl.
Source: https://hyperbolic.ai/docs/inference/text-apis (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** `openai_compat`, base `https://api.hyperbolic.ai/inference/v1`.
  Do not use the old `api.hyperbolic.xyz` URL: listing models there returns
  401 even with a valid key, which would look like a bad key.
- **Discovery:** the model list carries no context, price or capability data,
  so every model is "cost unknown" unless the owner enters prices. Shipping a
  built-in price table would go against the "no built-in prices" rule, so
  leave it to overrides.
- **Classification:** 401 → Auth; 402 `insufficient_balance` → QuotaExhausted;
  403 `inference_requires_pro` → `Auth` under the current mapping. It is really
  a funding problem. Both are `AccountUnavailable`, so failover behaves, but
  the health message should say "add credits (minimum $5)". Match
  `inference_requires_pro` in the body.
- The 400 context error has no documented wording. `from_http` will only catch
  it if the message contains one of the context-length phrases; otherwise it
  becomes `Fatal`.
- Recommended `FailureClass`: 401 → AccountUnavailable; 402/403 →
  AccountUnavailable; 404 → ModelIncompatible; 429 → Transient; 5xx →
  Transient; 400 → Fatal (or ModelIncompatible if context-related).
- Set `max_tokens` explicitly. The default for `glm-5.3-flash` is 2,048, which
  can produce empty answers from reasoning models (`finish_reason: "length"`).
