# Google Gemini

## Summary

The Gemini API (Gemini Developer API, keys from Google AI Studio). AmericanAI
already supports it as `ProviderKind::Gemini` through Google's
OpenAI-compatible endpoint (`https://generativelanguage.googleapis.com/v1beta/openai`).
Google also has a native REST API (`generateContent`) and now recommends a
newer Interactions API for new projects. Vertex AI is a separate Google Cloud
product that serves Gemini with Google Cloud (OAuth) authentication; see the
Vertex note at the end.

A Gemini consumer subscription (Google AI Pro/Ultra, "Gemini Advanced") is not
an API key.

**Gemini CLI and Google sign-in.** "Starting June 18, 2026, Gemini Code Assist
IDE extensions stopped serving requests for the Gemini Code Assist for
individuals, Google AI Pro, and Google AI Ultra tiers. This also applies to
usage of Gemini CLI", and "you can no longer use the Login with Google option
to access the IDE extensions or Gemini CLI"
([deprecation notice](https://developers.google.com/gemini-code-assist/docs/deprecations/code-assist-individuals), checked 2026-12-18).
Gemini CLI "will remain accessible via paid Gemini and Gemini Enterprise Agent
Platform API keys"
([Google blog, 2026-05-19](https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli/), checked 2026-12-18);
whether a free API key works there is unconfirmed. Google AI subscribers
(Free, Pro, Ultra) now use **Antigravity** (`agy`) instead; see
[MUST_SUPPORT.md](../MUST_SUPPORT.md#antigravity-google).

**AI Studio keys** have a free tier for some models, and Google uses free-tier
content "to improve our products" (see Pricing below).

Every fact below was checked 2026-12-18 against the linked page unless marked
"unconfirmed". The `ai.google.dev/gemini-api/docs/...` and `ai.google.dev/api/...`
URLs now 301-redirect to `aistudio.google.com/docs/...` and
`aistudio.google.com/api-reference/...`.

## Authentication

- Native API: key in the `x-goog-api-key` header
  (https://aistudio.google.com/api-reference and https://aistudio.google.com/docs/api-key,
  checked 2026-12-18).
- OpenAI-compatible endpoint: `Authorization: Bearer <GEMINI_API_KEY>`
  (https://aistudio.google.com/docs/openai, checked 2026-12-18).
- Every key belongs to a Google Cloud project, which holds billing and quotas
  (https://aistudio.google.com/docs/api-key). Imported projects may need
  verification before they can use the free tier.
- Key format: not described in official docs (unconfirmed). Do not validate by
  prefix.
- OAuth: the Gemini API docs mention OAuth only in passing; OAuth-based use is
  the Vertex AI path (below). Never use a Google account session/cookies.

## Base URL and endpoints

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| OpenAI-compatible base | `https://generativelanguage.googleapis.com/v1beta/openai/` | https://aistudio.google.com/docs/openai |
| Chat (compat) | `POST .../v1beta/openai/chat/completions` (streaming, tools, image/audio input, structured output) | same |
| Models list (compat) | `GET .../v1beta/openai/models` (list and retrieve) | same |
| Embeddings (compat) | `POST .../v1beta/openai/embeddings` (`gemini-embedding-2`, `gemini-embedding-001`) | same |
| Native base | `https://generativelanguage.googleapis.com/{v1beta or v1}` | https://aistudio.google.com/api-reference |
| Chat (native) | `POST /v1beta/models/{model}:generateContent` (called "legacy" there) | same |
| Streaming (native) | `POST /v1beta/models/{model}:streamGenerateContent` (SSE; `alt=sse` not documented on the checked page, unconfirmed) | same |
| Interactions API (recommended for new projects) | `POST /v1beta/interactions` | same |
| Models list (native) | `GET /v1beta/models` | https://aistudio.google.com/api-reference/models |
| Embeddings (native) | `POST /v1beta/models/{model}:embedContent` | https://aistudio.google.com/api-reference |
| Rerank | none found (unconfirmed) | - |

## OpenAI compatibility

Partial, and officially "still in beta"
(https://aistudio.google.com/docs/openai, checked 2026-12-18).

- Supported: chat completions (streaming, function calling, image and audio
  input, structured output), embeddings, models list/retrieve, image
  generation, batch jobs (but not batch file upload/download).
- `reasoning_effort` is mapped to Gemini thinking levels/budgets; mapping
  differs by model family. `"none"` disables thinking only on 2.5 models;
  Gemini 3 and 4 cannot turn reasoning off. `reasoning_effort` cannot be
  combined with `thinking_level` / `thinking_budget`.
- Gemini-specific options go in `extra_body` (e.g. `thinking_config` with
  `thinking_level`, `include_thoughts`; `cached_content`).
- Unlisted image parameters are silently ignored.
- Whether `stream_options.include_usage` and OpenAI-style rate-limit headers
  are supported: unconfirmed.

## Model discovery

- Native `GET /v1beta/models` returns per model: `name` (`models/{model}`),
  `baseModelId`, `version`, `displayName`, `description`, **`inputTokenLimit`**,
  **`outputTokenLimit`**, `supportedGenerationMethods` (e.g. `generateContent`,
  useful to filter chat vs embedding models), `temperature`, `maxTemperature`,
  `topP`, `topK`, and `thinking` (bool)
  (https://aistudio.google.com/api-reference/models, checked 2026-12-18).
  Pagination parameters were not documented on that page (unconfirmed).
- No pricing, modality or tool-support fields in either list.
- The compat `GET /v1beta/openai/models` returns OpenAI-shaped entries (the
  docs' example prints `model.id`); whether it carries any token limits is
  unconfirmed, probably not.

## Capabilities

From https://aistudio.google.com/docs/openai (checked 2026-12-18):

- Streaming: yes.
- Tools: yes (function calling). Google Search grounding only on Gemini 3+.
- Vision: yes (image input; audio input too).
- JSON / structured output: yes.
- Reasoning: yes (thinking; `thinking` flag in native model list).
- Embeddings: yes.
- Rerank: none found (unconfirmed).

## Pricing and free tier

- Official pricing: https://aistudio.google.com/docs/pricing ("Gemini Developer
  API pricing", checked 2026-12-18).
- Free tier exists: "Free input & output tokens", "Limited access to certain
  models" (several Flash, Flash-Lite, Live, TTS models; Pro-class models are
  not free). On the free tier, content is "used to improve our products"; on
  the paid tier it is not. The page does not promise the free tier is
  permanent, and says "model availability [is] subject to change". Never
  present it as free forever.
- Free-tier limits are much lower than paid; some projects need verification
  (https://aistudio.google.com/docs/rate-limits, checked 2026-12-18).
- Paid tiers: Tier 1 after setting up billing and adding at least $5 (prepay);
  Tier 2 at $100, Tier 3 at $1,000 (postpay variants add 3 / 30 day waits).
  Same source.

## Rate limits and usage info

- Dimensions: RPM, input TPM, RPD (some models also IPM, TPD). Limits are
  **per project, not per key**. RPD resets at midnight Pacific time
  (https://aistudio.google.com/docs/rate-limits, checked 2026-12-18).
- Rate-limit response headers: not documented (unconfirmed). Limits are shown
  in the AI Studio dashboard.
- Usage / balance API: none found for the Gemini API (unconfirmed). Usage is
  in AI Studio; billing in Google Cloud Billing.

Errors (https://aistudio.google.com/docs/api-errors, checked 2026-12-18):

| Situation | Status | Code |
|---|---|---|
| Rate limit (per minute/second) | 429 | `rate_limit_exceeded`, `too_many_requests` |
| Daily quota exhausted | 429 | `quota_exceeded` ("You have exceeded your daily quota") |
| Prepay credits depleted | 402 | `payment_required` ("Don't retry until credits are added") |
| Billing disabled / prerequisite | 400 | `failed_precondition` |
| Auth / permission / verification | 403 | `permission_denied` (also `FREE_TIER_VERIFICATION_REQUIRED`, "Your project has been denied access"; https://aistudio.google.com/docs/troubleshooting) |
| Bad request | 400 | `invalid_request` |
| Model not found | 404 | `model_not_found`, `not_found` |
| Server error | 500 | `api_error` |
| Overloaded / down | 503 | `service_unavailable` |
| Deadline | 504 | `deadline_exceeded` |

Exactly where these codes appear in the JSON body (and whether the
compat endpoint uses the same codes) is unconfirmed; Google APIs usually also
carry a status string such as `RESOURCE_EXHAUSTED` (unconfirmed for this API).
No `Retry-After` header is documented.

## Status page

Unconfirmed. `https://aistudio.google.com/status` exists but its content
could not be read without JavaScript (checked 2026-12-18).

## SDK

Google Gen AI SDK (https://aistudio.google.com/api-reference, checked
2026-12-18): Python `google-genai`, JS/TS `@google/genai`, Go
`google.golang.org/genai`, Java `com.google.genai:google-genai`, .NET
`Google.GenAI`. The OpenAI SDKs also work against the compat endpoint.

## Integration notes for AmericanAI

- Keep using `openai_compat` for chat; it is officially supported (beta).
- Consider a small native **discovery** step: call native `GET /v1beta/models`
  with `x-goog-api-key` to get `inputTokenLimit`, `outputTokenLimit`,
  `thinking`, and `supportedGenerationMethods` (filter out embedding-only and
  image models). The compat list does not give these.
- Do not send `reasoning_effort: "none"` to Gemini 3/4 models.
- **Classifier risk:** the current `from_http` marks any 429 whose body
  contains "quota" as `QuotaExhausted`. Google's rate-limit bodies typically
  mention quota (unconfirmed for the current API), so ordinary per-minute rate
  limits could take the account offline. Match on the specific codes:
  - 429 `rate_limit_exceeded` / `too_many_requests` -> `RateLimited` ->
    **Transient** (exponential backoff; no `Retry-After` documented).
  - 429 `quota_exceeded` (daily) -> `QuotaExhausted` -> **AccountUnavailable**
    until midnight Pacific.
  - 402 `payment_required` -> **AccountUnavailable**.
  - 400 `failed_precondition` (billing disabled) -> **AccountUnavailable**
    (currently would be Fatal).
  - 401 / 403 `permission_denied` -> `Auth` -> **AccountUnavailable**.
  - 404 `model_not_found` -> **ModelIncompatible**.
  - 500, 503, 504 -> **Transient**.
- Free-tier accounts: content may be used to improve Google's products. The
  desktop could show this when a user adds a Gemini key (no way to detect the
  tier from the API was found; unconfirmed).

### Note on Vertex AI

Gemini on Vertex AI has an OpenAI-compatible endpoint at
`https://aiplatform.googleapis.com/v1/projects/{project_id}/locations/{location}/endpoints/openapi`
with model ids like `google/<model>`. "Only Google Cloud Auth is supported
using the OpenAI library": an OAuth access token from Application Default
Credentials with scope `https://www.googleapis.com/auth/cloud-platform`, valid
about one hour and must be refreshed
(https://docs.cloud.google.com/vertex-ai/generative-ai/docs/start/openai,
checked 2026-12-18). AmericanAI has no `AuthMethod` for this; supporting
Vertex needs a new auth method (service-account JSON or ADC token refresh) and
a provider kind with project/location fields. Pricing and quotas for Vertex
are Google Cloud's, not AI Studio's (details unconfirmed here).
