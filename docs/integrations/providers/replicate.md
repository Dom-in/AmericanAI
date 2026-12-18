# Replicate

## Summary

Replicate runs open-source and proprietary models (image, video, audio and
language) behind a single **predictions** API: you create a prediction with
an `input` object whose shape is defined per model, then wait for it, poll
it, or stream its output over server-sent events. It is not a chat API and
no official OpenAI-compatible endpoint was found. Billing is by compute time
for most models, or per input/output for some official models. It is not in
the AmericanAI catalogue.

Sources: https://replicate.com/docs/reference/http and
https://replicate.com/docs/topics/billing (checked 2026-12-18).

## Authentication

- Header: `Authorization: Bearer <token>`; the docs show tokens as `r8_...`.
  (One PATCH example in the reference uses `Token` instead of `Bearer`; use
  `Bearer`.)
- Tokens are created at https://replicate.com/account/api-tokens.

Source: https://replicate.com/docs/reference/http (checked 2026-12-18)

## Base URL and endpoints

Base URL: `https://api.replicate.com/v1`.
Source: https://replicate.com/docs/reference/http (checked 2026-12-18)

| Purpose | Endpoint |
|---|---|
| Chat | None as such. Language models are run as predictions: `POST /v1/models/{owner}/{name}/predictions` (official models, body `{input}`) or `POST /v1/predictions` (body `{version, input}`) |
| Synchronous wait | header `Prefer: wait=n` (1–60 s); if not done, the prediction comes back in `starting` state and must be polled |
| Poll | `GET /v1/predictions/{id}`; status `starting`, `processing`, `succeeded`, `failed`, `canceled` |
| Cancel | `POST /v1/predictions/{id}/cancel` |
| Streaming | `urls.stream` in the prediction (when the model supports streaming), opened as SSE with `Accept: text/event-stream`; events `output` (plain text), `error` (JSON), `done` (JSON). The `stream` request field is deprecated. Source: https://replicate.com/docs/topics/predictions/streaming |
| Models list | `GET /v1/models` (`sort_by`, `sort_direction`) |
| Account | `GET /v1/account` (the user or organisation of the token) |
| Embeddings | No dedicated endpoint; embedding models run as predictions (**unconfirmed** per model) |
| Rerank | None found (**unconfirmed**) |

## OpenAI compatibility

**None found.** The HTTP reference documents no `/chat/completions`, and a
site search of replicate.com found no OpenAI-compatible endpoint (checked
2026-12-18). Model pages for hosted OpenAI models mention the Chat
Completions API, but calls go through Replicate's predictions API and
clients, e.g. `replicate.stream("openai/gpt-4.1", {input})`
(https://replicate.com/blog/openai-chat-models). Treat as **not
OpenAI-compatible**.

## Model discovery

`GET /v1/models` lists models; the fields returned (owner, name,
description, latest version, run count, input/output schema via the version)
are **unconfirmed** in the reference summary. Each model's input schema is
defined by the model (OpenAPI schema per version), so prompt, system prompt,
max tokens and so on have model-specific names. No context window, price or
tool-support fields were confirmed. Prices are on each model's page ("Run
time and cost").
Sources: https://replicate.com/docs/reference/http and
https://replicate.com/docs/topics/billing (checked 2026-12-18)

## Capabilities

- Streaming: yes, for models that support it (several Llama 3 models are
  named; see the "streaming language models" collection).
  Source: https://replicate.com/docs/topics/predictions/streaming (checked 2026-12-18)
- Tools, JSON / structured output, reasoning: no uniform API; depends on each
  model's input schema (**unconfirmed**).
- Vision: image inputs are model-specific input fields.
- Embeddings, rerank: only as ordinary predictions on suitable models.

## Pricing and free tier

Source: https://replicate.com/docs/topics/billing (checked 2026-12-18)

- Pay-as-you-go, billed for compute time. Public models: active processing
  time only. Private models and deployments: setup, idle and active time.
  Some official models are priced per input/output token instead (example:
  Llama 3.1 405B Instruct). Per-model prices are on each model page.
- Failed runs are not charged; canceled official-model runs may be.
- Free: "You can run select models for free, but after a bit you'll be asked
  to set up billing." No trial-credit amount is stated.
- Prepaid credit: usage deducts from the balance; at zero, new work stops.
  Auto-reload is available (see
  https://replicate.com/docs/topics/billing/prepaid-credit; details from
  search results, **unconfirmed** by direct fetch).

## Rate limits and usage info

Source: https://replicate.com/docs/topics/predictions/rate-limits (checked 2026-12-18)

- Create prediction: 600 requests per minute; all other endpoints: 3,000 per
  minute; short bursts allowed.
- Low balance: stronger limits apply as the balance nears zero (keep it above
  $20 with auto-reload). With granted credit and no payment method: 1 request
  per second, 6 per minute.
- `429` body: `{"detail":"Request was throttled. Your rate limit resets in ~30s."}`
  (or "Expected available in 1 second."). Rate-limit headers: **unconfirmed**.
- Usage/balance API: none found; `GET /v1/account` identifies the account only.
- Error codes: the error-code reference uses `E####` codes inside failed
  predictions, e.g. `E6716` timeout starting prediction (high load), `E1000`
  unknown/temporary error, `E8765` model health check failed. It gives no HTTP
  statuses, and no codes for auth, billing or missing models.
  Source: https://replicate.com/docs/reference/error-codes (checked 2026-12-18)
  HTTP statuses for bad token (`401`), exhausted credit (`402`?) and unknown
  model (`404`) are **unconfirmed**.

## Status page

The error-code page tells users to "check our status page". `replicatestatus.com`
now returns a 301 redirect to
`https://www.cloudflarestatus.com/services?search=replicate` (checked
2026-12-18), so Replicate's status is reported on Cloudflare's status page.

## SDK

Official clients for Python (`replicate`) and JavaScript (`replicate`), shown
throughout the docs (e.g. https://replicate.com/docs/get-started/python,
checked 2026-12-18). Replicate also has an MCP server
(https://replicate.com/docs/reference/mcp).

## Integration notes for AmericanAI

- **Adapter:** cannot reuse `openai_compat`. A native adapter would need to:
  create a prediction for `owner/name`, map `ChatRequest` messages into the
  model's own input fields (often `prompt` and `system_prompt`; differs per
  model, so it needs a per-model template), use `Prefer: wait=60`, fall back
  to polling, and for streaming open `urls.stream` and turn `output` events
  into text deltas, `error` into a ProviderError, `done` into the end.
- **Tool calling, usage tokens and per-token prices** are not uniformly
  available, so many gateway features (tools, cost per request) would be
  missing. Cost would be "unknown" unless the owner enters prices.
- **Recommendation:** low priority for a chat-first app. If wanted, add it
  later as a native adapter limited to a hand-curated list of chat models
  with known input schemas. Its strengths (image, video, audio models) are
  outside the gateway's current scope.
- **Recommended FailureClass mapping** (HTTP statuses besides 429 are
  unconfirmed):

| Response | ProviderError | FailureClass |
|---|---|---|
| 401 / 403 | Auth | AccountUnavailable |
| 402 or billing message (credit exhausted) | QuotaExhausted | AccountUnavailable |
| 429 "Request was throttled" | RateLimited (parse seconds from `detail`) | Transient |
| 404 unknown model/version | ModelNotFound | ModelIncompatible |
| 422 invalid `input` for the model schema | InvalidRequest | Fatal |
| Prediction `failed` with `E6716` / `E1000` | Server | Transient |
| Prediction `failed` with `E8765` | Server | Transient, then ModelIncompatible if repeated |
| Prediction stuck in `starting` past timeout | Timeout | Transient (cancel it to stop billing) |
