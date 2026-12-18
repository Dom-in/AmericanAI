# Cloudflare Workers AI

## Summary

Workers AI runs open models (Llama, Mistral, Qwen, gpt-oss, BGE embeddings
and others, ids starting `@cf/` or `@hf/`) on Cloudflare's network. It is
reachable over Cloudflare's REST API with an account-scoped URL, both in a
native format (`/ai/run/{model}`) and through an OpenAI-compatible endpoint.
Every account gets a daily free allocation of 10,000 "Neurons". It is not in
the AmericanAI catalogue; the OpenAI-compatible endpoint can be used today as
a `Custom` account.

Sources: https://developers.cloudflare.com/workers-ai/configuration/open-ai-compatibility/
and https://developers.cloudflare.com/workers-ai/platform/pricing/ (checked 2026-12-18).

## Authentication

- Header: `Authorization: Bearer <api_token>`.
- Token: a Cloudflare API token. The dashboard offers "Create a Workers AI API
  Token"; a custom token needs the permissions "Workers AI - Read" and
  "Workers AI - Edit".
- The **account ID** is required in every URL; it is shown on the Workers AI
  dashboard page under "Get Account ID".

Source: https://developers.cloudflare.com/workers-ai/get-started/rest-api/ (checked 2026-12-18)

## Base URL and endpoints

OpenAI-compatible base URL:
`https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1`
Source: https://developers.cloudflare.com/workers-ai/configuration/open-ai-compatibility/ (checked 2026-12-18)

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST .../ai/v1/chat/completions` | open-ai-compatibility page |
| Streaming | `stream: true`; details on the OpenAI endpoint **unconfirmed** | — |
| Responses | `POST .../ai/v1/responses`, gpt-oss models only, `stream: false` only | open-ai-compatibility page |
| Embeddings | `POST .../ai/v1/embeddings` | same |
| Models list | Not on the OpenAI-compatible path. Native: `GET https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/models/search` | https://developers.cloudflare.com/api/resources/ai/subresources/models/methods/list/ |
| Native run | `POST https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/run/{model}` | https://developers.cloudflare.com/workers-ai/get-started/rest-api/ |
| Rerank | No OpenAI-style rerank endpoint; reranker models via native `/ai/run` are **unconfirmed** | — |

## OpenAI compatibility

**Partial.** Chat completions and embeddings are OpenAI-compatible;
Responses only for gpt-oss and only non-streaming.
Source: open-ai-compatibility page (checked 2026-12-18)

Differences and gaps:

- No `/models` on the OpenAI path; discovery uses the native search endpoint.
- The native API wraps results in Cloudflare's envelope
  `{result, success, errors, messages}`
  (https://developers.cloudflare.com/workers-ai/get-started/rest-api/,
  checked 2026-12-18). Whether OpenAI-path errors use the OpenAI error shape
  or the Cloudflare envelope is **unconfirmed**.
- JSON mode (`response_format` with `json_object` or `json_schema`) is
  "compatible with OpenAI's implementation" but **does not support
  streaming**, and only some models support it.
  Source: https://developers.cloudflare.com/workers-ai/features/json-mode/ (checked 2026-12-18)
- Tool calling is supported by models fine-tuned for it (marked in the
  catalogue). Whether `tools` works through `/ai/v1/chat/completions` is
  **unconfirmed** on the function-calling page.
  Source: https://developers.cloudflare.com/workers-ai/features/function-calling/ (checked 2026-12-18)

## Model discovery

`GET /accounts/{account_id}/ai/models/search` with query parameters `search`,
`task` (e.g. "Text Generation"), `author`, `source`, `hide_experimental`,
`include_deprecated`, `per_page` (default 100), `page`, and
`format=openrouter` (returns `data` in an OpenRouter-style marketplace
format instead of the `result` envelope).
Source: https://developers.cloudflare.com/api/resources/ai/subresources/models/methods/list/ (checked 2026-12-18)

The per-model fields (context window, price, function-calling flag) are
**unconfirmed**: the reference only says it returns "a list of models". The
function-calling page says models are "marked with a function calling
property in the model catalog", so such a property exists in some form.

## Capabilities

- Streaming: yes for chat (native and, presumably, OpenAI path; the latter
  **unconfirmed**). JSON mode cannot stream.
- Tools: some models (see above).
- Vision: image-to-text models exist as a task; vision through the OpenAI
  chat path is **unconfirmed**.
- JSON / structured output: yes, listed models, non-streaming.
- Reasoning: reasoning models (e.g. `@cf/deepseek-ai/deepseek-r1-distill-qwen-32b`,
  gpt-oss) are in the catalogue; reasoning controls are **unconfirmed**.
- Embeddings: yes (`/ai/v1/embeddings`).
- Rerank: **unconfirmed**.

Sources: json-mode, function-calling and limits pages (checked 2026-12-18).

## Pricing and free tier

Source: https://developers.cloudflare.com/workers-ai/platform/pricing/ (checked 2026-12-18)

- Unit: Neurons. **Free allocation: 10,000 Neurons per day**, for everyone,
  resetting daily at **00:00 UTC**.
- Workers Free plan: usage is limited to the free allocation; beyond it,
  requests fail until the reset.
- Workers Paid plan: $0.011 per 1,000 Neurons above the free allocation.
- Per-model Neuron and per-token prices are listed on the same page.
- Some text-generation models require the Workers Paid plan (error 5035).
  Source: https://developers.cloudflare.com/workers-ai/platform/errors/ (checked 2026-12-18)

## Rate limits and usage info

- Rate limits (requests per minute, per task type): Text Generation 300, Text
  Embeddings 3,000 (`@cf/baai/bge-large-en-v1.5`: 1,500), Automatic Speech
  Recognition 720, Image-to-Text 720, Text-to-Image 720, Translation 720,
  Summarization 1,500, Text Classification 2,000. Paid-plan-only
  text-generation models: 20 rpm per account per model (50 with prepaid AI
  Gateway credits). Beta models may be lower.
  Source: https://developers.cloudflare.com/workers-ai/platform/limits/ (checked 2026-12-18)
- Rate-limit response headers: **unconfirmed** (not documented).
- Usage/balance API: Neuron usage is shown in the dashboard; a REST endpoint
  for remaining daily Neurons is **unconfirmed**.
- Error codes (Cloudflare internal code / HTTP status):
  Source: https://developers.cloudflare.com/workers-ai/platform/errors/ (checked 2026-12-18)
  - `3036` / 429 Account limited: "You have used up your daily free
    allocation of 10,000 neurons." (quota, until 00:00 UTC)
  - `3040` / 429 Out of capacity: "Capacity temporarily exceeded, please try
    again." (transient)
  - `5007` / 400 No such model or task; `3042` / 404 Invalid model ID;
    `5028` / 410 Model deprecated
  - `5035` / 403 Model requires Workers Paid plan; `5016` / 403 model licence
    agreement not accepted (Llama 3.2); `5018`, `3041` / 403 private model not
    allowed; `3023` / 403 Account blocked
  - `3007` / 408 timeout; `3008` / 408 aborted; `3006` / 413 request too
    large; `3003` / 400 incomplete request
  - Authentication failures (bad token): Cloudflare API standard error,
    exact code **unconfirmed**.

## Status page

https://www.cloudflarestatus.com — Cloudflare's status page. A dedicated
"Workers AI" component was not visible on the front page; the component list
is under "Services & Sites" (**unconfirmed** whether Workers AI is a separate
component) (checked 2026-12-18).

## SDK

The OpenAI SDKs with the base URL above; inside Workers, the `env.AI`
binding; `@cloudflare/ai-utils` for embedded function calling. The Cloudflare
REST API SDKs (TypeScript, Python, Go) cover the native endpoints.
Sources: open-ai-compatibility and function-calling pages (checked 2026-12-18).

## Integration notes for AmericanAI

- **Adapter:** `openai_compat` for chat, streaming and embeddings, with a
  base URL templated on the account ID. A new `ProviderKind` would need a
  second credential field (account ID) besides the token, or ask the user to
  paste the full base URL (works today via `Custom`).
- **Model discovery needs a native step:** the OpenAI path has no `/models`.
  Call `/ai/models/search?task=Text Generation` (or with
  `format=openrouter`, whose `data` array may already fit `parse_models`;
  field names **unconfirmed**, test against a live account).
- **Pricing:** Neuron-based prices do not map directly to per-token prices
  in the API; use owner overrides or the per-token figures on the pricing
  page. Cost should stay "unknown" rather than zero under the free
  allocation, because usage above it is billed on the Paid plan.
- **Free-allocation exhaustion is misclassified today.** It arrives as HTTP
  429 with code 3036 and the text "used up your daily free allocation". The
  429 keyword check looks for "quota", "credit", "billing",
  "insufficient_quota", none of which match, so it becomes RateLimited
  (Transient) and the router will retry a dead account. Add "allocation" or
  code `3036` to the quota keywords; cooldown should last until the next
  00:00 UTC.
- **`5007` "No such model"** is a 400 and becomes InvalidRequest (Fatal);
  it should be ModelNotFound. Add "no such model" to a model-not-found check.
- **Recommended FailureClass mapping:**

| Response | ProviderError | FailureClass |
|---|---|---|
| 401 / 403 auth (bad token) | Auth | AccountUnavailable |
| 429 code 3036 (daily free Neurons used) | QuotaExhausted | AccountUnavailable (until 00:00 UTC) |
| 429 code 3040 (out of capacity) | RateLimited | Transient |
| 429 rate limit (rpm) | RateLimited | Transient |
| 403 code 5035 (needs Paid plan), 5016, 5018, 3041 | Unsupported | ModelIncompatible |
| 403 code 3023 (account blocked) | Auth | AccountUnavailable |
| 400 code 5007, 404 code 3042, 410 code 5028 | ModelNotFound | ModelIncompatible |
| 413 code 3006 | ContextTooLong | ModelIncompatible |
| 408 code 3007 | Timeout | Transient |
| 5xx | Server | Transient |
