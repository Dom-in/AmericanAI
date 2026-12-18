# LiteLLM Proxy

## Summary

LiteLLM Proxy (also called LiteLLM Gateway) is an open-source, self-hosted
OpenAI-compatible server that sits in front of many providers. The operator
configures deployments in `config.yaml` or through the admin API, issues
virtual keys with budgets and rate limits, and LiteLLM tracks spend per key
using its built-in model cost map. For AmericanAI it is a user-run server,
like vLLM, but with prices, capability flags and spend available through
extra endpoints. It is not in the catalogue today; it works as a `Custom`
account pointing at the proxy (for example `http://localhost:4000/v1`).

Sources: https://docs.litellm.ai/docs/proxy/virtual_keys and
https://docs.litellm.ai/docs/proxy/model_management (checked 2026-12-18).

## Authentication

- Header: `Authorization: Bearer <key>`. The operator can configure another
  header name with `litellm_key_header_name` (docs example: `X-Litellm-Key`).
- Keys start with `sk-`: the master key "must start with `sk-`" and generated
  virtual keys are `sk-...`.
- The user should be given a **virtual key**, not the master key.

Source: https://docs.litellm.ai/docs/proxy/virtual_keys (checked 2026-12-18)

## Base URL and endpoints

No fixed base URL: it is wherever the operator runs the proxy (docs examples
use `http://0.0.0.0:4000`).

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST /v1/chat/completions` (also `/chat/completions`) | https://docs.litellm.ai/docs/proxy/budget_exceeded_errors |
| Responses | `POST /v1/responses` | same |
| Anthropic Messages | `POST /v1/messages` | https://docs.litellm.ai/docs/proxy/error_reference |
| Streaming | `stream: true` (OpenAI semantics) | OpenAI-compatible proxy; detail **unconfirmed** |
| Models list | `GET /v1/models` (OpenAI shape) | https://docs.litellm.ai/docs/proxy/model_discovery |
| Model info | `GET /model/info`, `GET /v1/model/info` | https://docs.litellm.ai/docs/proxy/model_management, https://docs.litellm.ai/docs/proxy/model_discovery |
| Embeddings | `POST /v1/embeddings` | https://docs.litellm.ai/docs/proxy/budget_exceeded_errors |
| Rerank | `POST /rerank`, Cohere-compatible request (`model`, `query`, `documents`, `top_n`) | https://docs.litellm.ai/docs/rerank |
| Health | `GET /health` (sends a real test request to each deployment; costs tokens) | https://docs.litellm.ai/docs/proxy/health |
| Key info | `GET /key/info?key=<key>` | https://docs.litellm.ai/docs/proxy/virtual_keys |

## OpenAI compatibility

**Full** for chat, embeddings and models; this is the proxy's primary
interface. Differences:

- Error body: `{"error": {"message", "type", "param", "code"}}` where `code` is
  the HTTP status **as a string**. For provider failures `message` names both
  the LiteLLM and the provider exception (`<Provider>Exception`).
  Source: https://docs.litellm.ai/docs/proxy/error_reference (checked 2026-12-18)
- Model names are the operator's `model_name` aliases (model groups), not
  vendor ids.
- Extra response headers carry cost, spend and routing detail (below).

## Model discovery

- `GET /v1/models`: OpenAI-style list, filtered to what the virtual key may
  use. Whether it carries prices or context windows is **unconfirmed**;
  assume it does not.
  Source: https://docs.litellm.ai/docs/proxy/model_discovery (checked 2026-12-18)
- `GET /model/info` (and `/v1/model/info`): every deployment the key may see,
  API keys masked, with `model_info` merged with LiteLLM's cost-map entry.
  Sources: https://docs.litellm.ai/docs/proxy/model_management and
  https://docs.litellm.ai/docs/proxy/model_cost_map_fields (checked 2026-12-18)
  Cost-map fields:
  - `max_input_tokens`, `max_output_tokens`, `max_tokens` (legacy)
  - `input_cost_per_token`, `output_cost_per_token` (**USD per token**)
  - `mode` (`chat`, `embedding`, `image_generation`, `responses`, ...)
  - `supports_function_calling`, `supports_vision`,
    `supports_response_schema`, `supports_reasoning`,
    `supports_prompt_caching` (an omitted flag is shown as `null`: no claim)
  The exact top-level JSON layout of the response (for example `data[]` with
  `model_name`, `litellm_params`, `model_info`) is **unconfirmed**; the docs
  page says it returns "a fixed set of fields".

## Capabilities

Whatever the upstream deployment supports; LiteLLM reports it through the
`supports_*` flags and `mode` above. Streaming, tools, vision, JSON schema
output, reasoning, embeddings and rerank are all exposed as endpoints or
parameters (sources above). Accuracy of the flags depends on LiteLLM's cost
map and on the operator's `model_info` overrides.

## Pricing and free tier

- LiteLLM itself is open source; the user pays the upstream providers through
  the keys configured in the proxy. There is no LiteLLM free tier to report.
- Prices come from LiteLLM's model cost map, overridable per deployment in
  `model_info` (`input_cost_per_token`, etc.).
  Sources: https://docs.litellm.ai/docs/proxy/model_cost_map_fields and
  https://docs.litellm.ai/docs/proxy/custom_pricing (checked 2026-12-18)
- Enterprise features of LiteLLM are commercially licensed; not relevant to
  calling the proxy.

## Rate limits and usage info

- Per-key budgets and `tpm_limit` / `rpm_limit` are set by the operator.
  Source: https://docs.litellm.ai/docs/proxy/virtual_keys (checked 2026-12-18)
- `GET /key/info?key=...` returns `info.spend` (USD, updated on each call),
  `info.expires`, `info.models` and more. The sample is shown authenticated
  with the master key; whether a virtual key can query itself is
  **unconfirmed**. Fields `max_budget`, `budget_reset_at` are referenced but
  not shown in the sample (**unconfirmed** in the response). Same source.
- Response headers:
  Source: https://docs.litellm.ai/docs/proxy/response_headers (checked 2026-12-18)
  - `x-ratelimit-remaining-requests`, `x-ratelimit-remaining-tokens`,
    `x-ratelimit-limit-requests`, `x-ratelimit-limit-tokens`,
    `x-ratelimit-reset-requests`, `x-ratelimit-reset-tokens` (the key's limits
    if set, otherwise passed through from the provider, otherwise `None`)
  - `x-litellm-response-cost` (and `-input`, `-output`, `-cache-read`,
    `-cache-creation`, `-reasoning`, `-tool-usage` on non-streaming responses)
  - `x-litellm-key-spend` (total spend of the key)
  - `x-litellm-model-group`, `x-litellm-model-id`, `x-litellm-attempted-retries`,
    `x-litellm-attempted-fallbacks`, `x-litellm-version`
  - per-model key limits: `x-litellm-key-remaining-requests-<model>`
    (https://docs.litellm.ai/docs/proxy/rate_limits)
- Error codes: Source: https://docs.litellm.ai/docs/proxy/error_reference and
  https://docs.litellm.ai/docs/proxy/budget_exceeded_errors (checked 2026-12-18)
  - `401` virtual key unknown or expired (`token_not_found_in_db`,
    `expired_key`), or the upstream credential was rejected
  - `403` key/team/user not allowed this model (`key_model_access_denied`)
  - `422` **budget exceeded**, `type: "budget_exceeded"` (default since
    v1.104.0; configurable via `litellm_settings.budget_exceeded_status_code`,
    commonly set to `429`; older releases returned 429)
  - `429` gateway rate limit (`type: throttling_error`, headers `retry-after`,
    `rate_limit_type`, `rate_limited_by`, `reset_at`); a 429 without those
    headers and with `<Provider>Exception` in the message came from upstream;
    a 429 starting "No deployments available for selected model" is a routing
    cooldown
  - `404` model or route not found; `400` `ContextWindowExceededError`
  - `503` upstream unavailable or overloaded; `500` with "Connection error."
    when the provider was never reached

## Status page

None: it is self-hosted. `GET /health` (costly) or the proxy's own liveness
probes serve that role; see https://docs.litellm.ai/docs/proxy/health
(checked 2026-12-18).

## SDK

LiteLLM's Python SDK (`litellm`) can call the proxy, and any OpenAI SDK works
against it.
Source: https://docs.litellm.ai/docs/providers/litellm_proxy (checked 2026-12-18)

## Integration notes for AmericanAI

- **Adapter:** `openai_compat` for chat, streaming and embeddings. Treat it
  like a local server (no fixed base URL, user-supplied) but **not** priced at
  zero: the proxy's upstream calls cost money.
- **Model discovery:** `/v1/models` gives only ids. A small LiteLLM step
  should call `/model/info` and map `max_input_tokens` → context window,
  `max_output_tokens` → max output, `input_cost_per_token` ×1e6 /
  `output_cost_per_token` ×1e6 → pricing, `supports_function_calling` →
  tools, `supports_vision` → vision, `supports_response_schema` → structured
  output, `supports_reasoning` → reasoning, and skip `mode != chat`.
- **Exact cost:** `x-litellm-response-cost` gives the proxy's own cost per
  request; it could be recorded in preference to a computed one.
- **Budget error is misclassified today.** `from_http` maps `422` to
  `InvalidRequest` (Fatal) unless the body contains "credit balance" or
  "insufficient_quota". LiteLLM's default budget refusal is `422` with
  `budget_exceeded`. Add `budget_exceeded` to the quota keywords (for both
  422 and 429), so it becomes QuotaExhausted.
- **Context errors:** LiteLLM names them `ContextWindowExceededError`. If the
  upstream message does not also contain one of the existing phrases
  ("context length", "maximum context", ...), the error falls to
  InvalidRequest (Fatal). Adding `contextwindowexceeded` to the keyword list
  would cover it.
- **Recommended FailureClass mapping:**

| Response | ProviderError | FailureClass |
|---|---|---|
| 401 | Auth | AccountUnavailable |
| 403 `key_model_access_denied` | ModelNotFound | ModelIncompatible (today: Auth → AccountUnavailable, which benches the whole account) |
| 422 or 429 with `budget_exceeded` | QuotaExhausted | AccountUnavailable |
| 429 (gateway throttling or upstream) | RateLimited | Transient |
| 429 "No deployments available" | RateLimited | Transient |
| 404 | ModelNotFound | ModelIncompatible |
| 400 `ContextWindowExceededError` | ContextTooLong | ModelIncompatible |
| 500 "Connection error." / 503 | Server | Transient |
| Connection refused to the proxy | Network | Transient |
