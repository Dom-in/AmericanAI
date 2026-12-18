# Baseten

## Summary

Baseten is an inference platform. Its **Model APIs** product serves a
catalogue of about twenty hosted open and proprietary models (GLM, DeepSeek,
Kimi, gpt-oss and others) on shared infrastructure, billed per million
tokens, through OpenAI Chat Completions, OpenAI Responses and Anthropic
Messages compatible endpoints. (Baseten also hosts dedicated deployments of
custom models; those are out of scope here.) It is not in the AmericanAI
catalogue; the Model APIs endpoint can be used today as a `Custom` account.

Source: https://docs.baseten.co/development/model-apis/overview (checked 2026-12-18)

## Authentication

- Inference: `Authorization: Bearer <BASETEN_API_KEY>`. With the Anthropic
  SDK the default `x-api-key` header must be overridden to send the key in
  `Authorization`.
  Source: https://docs.baseten.co/development/model-apis/overview (checked 2026-12-18)
- Management API (`api.baseten.co`): `Authorization: Bearer <api_key>`; the
  legacy `Authorization: Api-Key <api_key>` is still accepted.
  Source: https://docs.baseten.co/reference/management-api/model-apis/gets-a-model-api-by-name (checked 2026-12-18)
- Key format/prefix: **unconfirmed**.

## Base URL and endpoints

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST https://inference.baseten.co/v1/chat/completions` | https://docs.baseten.co/development/model-apis/overview |
| Responses | `POST https://inference.baseten.co/v1/responses` (stateless: send the full conversation each call) | same |
| Anthropic Messages | base `https://inference.baseten.co` | same |
| Streaming | `stream: true`; stream ends with `data: [DONE]` | https://docs.baseten.co/inference/errors |
| Models list | `GET https://inference.baseten.co/v1/models` | https://docs.baseten.co/development/model-apis/overview |
| Model API detail (limits, prices) | `GET https://api.baseten.co/v1/model_apis/{model}`; list `GET https://api.baseten.co/v1/model_apis` | https://docs.baseten.co/reference/management-api/model-apis/gets-a-model-api-by-name |
| Usage | `GET /v1/model_apis/usage` | https://docs.baseten.co/inference/model-apis/rate-limits-and-budgets |
| Costs | `GET /v1/billing/model_apis` | same |
| Embeddings, rerank | Not part of Model APIs as documented (**unconfirmed**; embeddings are offered for dedicated deployments) | — |

## OpenAI compatibility

**Full for chat completions and Responses** (plus Anthropic Messages).
Source: https://docs.baseten.co/development/model-apis/overview (checked 2026-12-18)

Differences:

- Model ids are Baseten slugs (`zai-org/GLM-5.3`, `deepseek-ai/DeepSeek-V4.1-Flash`);
  "Fast" variants are separate slugs with their own prices and limits.
- Some models accept only strict tools; allowed tool options vary by model.
- Error body may be `{"error": "<message>"}` (a plain string) or a
  structured object such as `{"error": {"code": 404, "message": "...", "param": "model"}}`.
- Baseten can send `200` headers and then end a stream **without an error
  event** (timeout, model unavailable). "Treat a missing stream-end marker as
  a failed request."
- Non-standard status `529` for load shedding.

Source for the last three: https://docs.baseten.co/inference/errors (checked 2026-12-18)

## Model discovery

- `GET https://inference.baseten.co/v1/models` lists "the current model
  catalog and metadata, including pricing, context windows, and supported
  features" (per Baseten's overview, quoted in search results). The exact
  field names in this response are **unconfirmed**.
- The management API `GET https://api.baseten.co/v1/model_apis/{name}`
  returns `name`, `display_name`, `description`, `model_family`,
  `release_date`, `invoke_url`, `context_length`,
  `cost_per_million_cached_input_tokens`, and `team_details[]` with
  `rate_limits`, `cost_per_million_input_tokens`,
  `cost_per_million_output_tokens` (the top-level input/output cost and
  `rate_limits` fields are deprecated). Tool or vision flags are not in this
  schema.
  Source: https://docs.baseten.co/reference/management-api/model-apis/gets-a-model-api-by-name (checked 2026-12-18)

## Capabilities

Source: https://docs.baseten.co/development/model-apis/overview (checked 2026-12-18)

- Streaming: yes (stream-end markers documented in the errors page).
- Tools: "The language models in this table support tool calling, structured
  outputs, and JSON mode." Some models also support deferred tool loading.
- JSON / structured output: yes (same quote).
- Reasoning: varies by model (always on, on by default, or opt-in).
- Vision: per model, **unconfirmed**.
- Embeddings, rerank: not in Model APIs (**unconfirmed**).

## Pricing and free tier

- Prices per million input, cached input and output tokens, by model, on
  https://www.baseten.co/pricing (examples on 2026-12-18: GPT OSS 120B $0.10
  in / $0.50 out; Kimi K3 $3.00 in / $0.30 cached / $15.00 out). Fast variants
  are priced separately.
  Sources: https://www.baseten.co/pricing and
  https://docs.baseten.co/inference/model-apis/pricing-and-limits (checked 2026-12-18)
- Free tier or trial credits: **not mentioned** on either page (unconfirmed;
  assume none).
- Workspace monthly budgets can be set and enforced; once reached, Model API
  requests are rejected.
  Source: https://docs.baseten.co/inference/model-apis/rate-limits-and-budgets (checked 2026-12-18)

## Rate limits and usage info

Source: https://docs.baseten.co/inference/model-apis/pricing-and-limits (checked 2026-12-18)

- Default limits per tier: Basic unverified 15 RPM / 100,000 TPM; Basic
  verified 120 RPM / 500,000 TPM; Pro 120 RPM / 1,000,000 TPM; Enterprise
  custom. Limits can differ by model. Limits replenish continuously.
- Headers: `x-ratelimit-limit-requests`, `x-ratelimit-remaining-requests`,
  `x-ratelimit-limit-tokens`, `x-ratelimit-remaining-tokens`.
- Usage and cost APIs: `GET /v1/model_apis/usage` (tokens and requests by
  time bucket; filter by key, user, model, team) and
  `GET /v1/billing/model_apis` (daily costs). Usage kept 92 days; cost data
  from 5 Aug 2026. No balance endpoint found.
  Source: https://docs.baseten.co/inference/model-apis/rate-limits-and-budgets (checked 2026-12-18)
- Error codes (https://docs.baseten.co/inference/errors, checked 2026-12-18):
  - `400`, `401`, `403`, `404`: bad request, invalid/missing key, wrong model
    slug or wrong regional endpoint
  - `402`: billing or payment issue on the account
  - `413`: body too large
  - `429`: rate limit exceeded **or** no serving capacity (capacity errors
    were moved to 529 by the 3 Dec 2026 overload rollout; decision models may
    still use 429)
  - `499`: client disconnected
  - `500`, `502`, `504`: internal, gateway, timeout; `503`: mostly transient
  - `529`: request shed, capacity exhausted; honour `Retry-After`
  - Budget-reached rejection: status **unconfirmed**.

## Status page

https://status.baseten.co — components include "Model APIs", "Dedicated
Inference", "Model Management API" and per-region entries (checked
2026-12-18).

## SDK

No Baseten-specific inference SDK is required: the docs use the OpenAI SDKs
(Chat Completions, Responses) and the Anthropic SDK (Messages), plus the
`baseten` CLI (`baseten model-api list`, `describe`, `usage`).
Source: https://docs.baseten.co/development/model-apis/overview (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** `openai_compat` with base URL `https://inference.baseten.co/v1`.
  Could be a new `ProviderKind` or `Custom`.
- **Model discovery:** `/v1/models` is the right call; confirm its field
  names against a live account. If it does not carry prices in a form
  `parse_model` reads, fetch `GET https://api.baseten.co/v1/model_apis` and
  use `context_length` and `team_details[].cost_per_million_*` (already per
  million, no 1e6 multiplication).
- **Truncated streams:** a stream that closes without `data: [DONE]` must be
  an error, not a short success. Check whether `StreamAccumulator` emits a
  final response when the byte stream ends without `[DONE]`; if so, make that
  case a `Server` (Transient) error.
- **529:** `from_http` already maps 529 to RateLimited; it passes
  `retry_after` through, which Baseten may set. Good.
- **Plain-string error bodies** (`{"error": "<message>"}`) reach the keyword
  checks as text, so classification still works.
- **Recommended FailureClass mapping:**

| Response | ProviderError | FailureClass |
|---|---|---|
| 401 / 403 | Auth | AccountUnavailable |
| 402 | QuotaExhausted | AccountUnavailable |
| 404 (wrong slug) | ModelNotFound | ModelIncompatible |
| 413 | ContextTooLong | ModelIncompatible |
| 400 with context-length text | ContextTooLong | ModelIncompatible |
| 429 | RateLimited | Transient |
| 529 | RateLimited (Retry-After) | Transient |
| 500 / 502 / 503 / 504 | Server / Timeout | Transient |
| 200 stream ending without `[DONE]` | Server | Transient |
