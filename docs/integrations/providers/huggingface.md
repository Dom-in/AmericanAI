# Hugging Face Inference Providers

## Summary

Hugging Face Inference Providers is a serverless router: one Hugging Face
token reaches open-weight models served by partner providers (Together,
Fireworks, Novita, Cerebras, Groq and others), billed by Hugging Face at the
provider's price with no markup. For chat, speech and embeddings, Hugging
Face states that routing is powered by OpenRouter, with automatic failover
between providers. It is already in the catalogue (`ProviderKind::HuggingFace`,
base URL `https://router.huggingface.co/v1`, OpenAI chat protocol).

Source for this summary: https://huggingface.co/docs/inference-providers/index
and https://huggingface.co/docs/inference-providers/routing (checked 2026-12-18).

## Authentication

- Header: `Authorization: Bearer <HF_TOKEN>`.
- Token: a Hugging Face User Access Token. The docs ask for a
  **fine-grained** token with the permission "Make calls to Inference
  Providers", created at https://huggingface.co/settings/tokens.
  Source: https://huggingface.co/docs/inference-providers/index (checked 2026-12-18)
- Token prefix (`hf_`): **unconfirmed** in the pages checked.
- Organisation billing: add `X-HF-Bill-To: <org-name>` (or a resource-group
  id) to bill a Team or Enterprise organisation.
  Source: https://huggingface.co/docs/inference-providers/pricing (checked 2026-12-18)
- No OAuth flow for API use was checked; the token is the documented method.

## Base URL and endpoints

Base URL: `https://router.huggingface.co/v1`.

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` | https://huggingface.co/docs/inference-providers/index |
| Streaming | `stream: true` on chat | same (shown in the cURL example as `"stream": false`; streaming detail **unconfirmed** beyond OpenAI compatibility) |
| Models list | `GET /v1/models`, `GET /v1/models/{model-id}` | https://huggingface.co/docs/inference-providers/hub-api |
| Embeddings | `POST /v1/embeddings` | https://huggingface.co/docs/inference-providers/routing |
| Speech to text | `POST /v1/audio/transcriptions` | same |
| Text to speech | `POST /v1/audio/speech` | same |
| Rerank | No OpenAI-style rerank endpoint on the router. "text-ranking" runs on the `hf-inference` provider through the Hugging Face client libraries; its HTTP path is **unconfirmed** | https://huggingface.co/docs/inference-providers/pricing |

Other tasks (text-to-image and so on) use the Hugging Face client libraries,
not the OpenAI-compatible router.

Provider selection by model-id suffix: `:fastest`, `:cheapest`, or a provider
name such as `:novita` (pins that provider, no failover).
Source: https://huggingface.co/docs/inference-providers/routing (checked 2026-12-18)

## OpenAI compatibility

**Full for chat; partial overall.** The docs call the router a "drop-in
replacement for the OpenAI chat completions API", with OpenAI-compatible
endpoints for speech and embeddings too.
Source: https://huggingface.co/docs/inference-providers/index (checked 2026-12-18)

Differences:

- Model ids are Hugging Face repo ids (`org/model`), optionally with a policy
  or provider suffix.
- `/v1/models` has a different shape from OpenAI's and from OpenRouter's (see
  below): context length and prices are nested per provider.
- Error bodies from upstream providers may pass through in the provider's own
  shape (forum reports, **unconfirmed** in official docs).

## Model discovery

`GET https://router.huggingface.co/v1/models` lists chat models served by at
least one provider. Each entry has `id`, `object`, `created`, `owned_by`,
`architecture.input_modalities`, `architecture.output_modalities`, an optional
`reasoning` object (`mandatory`, `default_enabled`, `supported_efforts`,
`default_effort`, `supports_max_tokens`), and a `providers` array. Each
provider entry may have:
Source: https://huggingface.co/docs/inference-providers/hub-api (checked 2026-12-18)

- `provider`, `provider_name`, `status` (`live` or `error`)
- `context_length`, `max_completion_tokens`
- `pricing`: `input`, `output` in **USD per million tokens** (numbers), and
  optionally `input_cache_read`, `input_cache_write`
- `is_free` (temporary promotion; prices then 0)
- `supports_tools`, `supports_structured_output`, `supported_parameters`
- `quantization`, `first_token_latency_ms`, `throughput`,
  `uptime_last_day_percent`, `is_model_author`

The example request in the docs is unauthenticated (`curl -s
https://router.huggingface.co/v1/models`).

The Hub API (`https://huggingface.co/api/models?inference_provider=...`,
`?expand[]=inferenceProviderMapping`) lists models per provider and is used by
the client libraries. Same source.

## Capabilities

From the `/v1/models` fields above and the index page (checked 2026-12-18):

- Streaming: yes (OpenAI-compatible chat).
- Tools: per provider, `supports_tools`.
- Vision: per model, `architecture.input_modalities`.
- JSON / structured output: per provider, `supports_structured_output`.
- Reasoning: per model, the `reasoning` object.
- Embeddings: yes, `/v1/embeddings`.
- Rerank: not on the router (see above).

## Pricing and free tier

Source: https://huggingface.co/docs/inference-providers/pricing (checked 2026-12-18)

- Pay-as-you-go at the provider's rate, "no markup from Hugging Face". Per
  model, per provider prices are in `/v1/models` and at
  https://huggingface.co/inference/models.
- Included monthly credits: **Free users: none** (must purchase credits);
  PRO users: $2.00/month; Team or Enterprise: $2.00 per seat per month. The
  credits are general compute credits, spendable across Hugging Face compute
  products, and are applied before pay-as-you-go billing.
- Older third-party summaries mention a small free allowance (around $0.10 per
  month) for free accounts; the current official page says "None". Treat the
  free tier as **not available**.
- `is_free` on a provider marks a temporary promotion, not a lasting free
  tier.

## Rate limits and usage info

- Spend is visible at https://huggingface.co/settings/billing and per model
  and provider at https://huggingface.co/settings/inference-providers/overview.
  Source: pricing page above.
- Usage API: **Enterprise only**, organisations only:
  `GET https://huggingface.co/api/organizations/{name}/billing/usage/inference?startDate=...&endDate=...&limit=...`,
  a daily time series by member, model and provider (requests, cost in cents,
  token counts). No personal-account balance API was found. Same source.
- Rate-limit numbers and response headers for the router: **unconfirmed**; no
  official page found. Upstream providers' 429s can pass through.
- Error codes: `402` when included or purchased credits are exhausted and
  `429` for rate limits are reported in Hugging Face forum threads, not in the
  official docs, so they are **unconfirmed**
  (e.g. https://discuss.huggingface.co/t/hugging-face-payment-error-402-youve-exceeded-monthly-quota/144968).
  `401`/`403` for a bad or under-scoped token is likewise **unconfirmed**.

## Status page

https://status.huggingface.co (Better Stack). Components: Hub, Git Hosting
and Serving, Inference Endpoints (UI and API), Spaces, CDN, Jobs.
**Inference Providers is not a listed component** (checked 2026-12-18).

## SDK

- Python: `huggingface_hub` (`InferenceClient`).
- JavaScript: `@huggingface/inference` (`InferenceClient`).
- The OpenAI SDKs work with the router base URL.

Source: https://huggingface.co/docs/inference-providers/index (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** keep `openai_compat` for chat and streaming.
- **Model discovery needs a small Hugging Face-specific parser.** The current
  `parse_model` looks for top-level `context_length` and `pricing`, so on this
  endpoint it finds neither: models arrive with no context window, no price
  and no tool flags. Suggested rule: pick the provider entry with
  `status == "live"` (or aggregate: the maximum `context_length`, the minimum
  `pricing.input`/`output`, `supports_tools` true if any live provider), and
  read prices as USD per million (no 1e6 multiplication). Because the router
  picks the provider per request, the price used for cost should be marked as
  an estimate, or the model id should be pinned with a `:provider` suffix when
  exact cost matters.
- The `reasoning` object maps directly to `capabilities.reasoning`.
- **Connection test:** `/v1/models` appears to work without a token, so it
  does not prove the key is valid. A cheap authenticated check is needed
  (for example `GET https://huggingface.co/api/whoami-v2`; that endpoint is
  **unconfirmed** in the pages checked) or a 1-token chat request.
- **Recommended FailureClass mapping** (the codes themselves are unconfirmed;
  the generic `from_http` already does this):

| Response | ProviderError | FailureClass |
|---|---|---|
| 401 / 403 | Auth | AccountUnavailable |
| 402 (credits exhausted) | QuotaExhausted | AccountUnavailable |
| 429 | RateLimited | Transient |
| 404 or "model not supported by provider" | ModelNotFound | ModelIncompatible |
| 400 with context-length text | ContextTooLong | ModelIncompatible |
| 5xx | Server | Transient |
| Pinned provider (`:novita`) failing | Server | Transient; consider dropping the suffix on retry, since a pinned provider is never replaced |
