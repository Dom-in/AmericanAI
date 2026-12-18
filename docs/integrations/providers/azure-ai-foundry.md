# Microsoft Azure AI Foundry / Azure OpenAI

## Summary

Azure OpenAI is OpenAI's models hosted in the user's own Azure subscription,
now part of Microsoft Foundry ("Azure OpenAI in Microsoft Foundry Models").
Foundry also serves other vendors' models (Microsoft's own, DeepSeek, Grok,
Mistral, Anthropic and others) from the same resource. Since August 2025 there
is a "v1" API at `https://<resource>.openai.azure.com/openai/v1/` that works
with the standard OpenAI client and no longer needs a dated `api-version`.

AmericanAI has no `ProviderKind` for it. `PROVIDERS.md` says Azure with an API
key "might work through Custom, untested". This research says yes, the v1 API
is designed for that, with two caveats (deployment names, `api-key` header)
listed below.

Every fact below was checked 2026-12-18 against the linked page unless marked
"unconfirmed".

## Authentication

- API key in the **`api-key`** header, or the key in the `authorization`
  header; or Microsoft Entra ID (OAuth 2.0) bearer tokens with scope
  `https://cognitiveservices.azure.com/.default`. "Endpoints accept any one of"
  these (https://learn.microsoft.com/en-us/rest/api/microsoft-foundry/azureopenai/models,
  checked 2026-12-18).
- The v1 guide uses the plain OpenAI client with `api_key=<Azure key>`
  (which sends `Authorization: Bearer <key>`) and `base_url=.../openai/v1/`;
  its REST examples use `api-key: $AZURE_OPENAI_API_KEY`, and
  `Authorization: Bearer <Entra token>` for Entra ID; Entra token scope in
  that guide is `https://ai.azure.com/.default`
  (https://learn.microsoft.com/en-us/azure/foundry/openai/api-version-lifecycle,
  checked 2026-12-18).
- Entra ID requires the `Cognitive Services OpenAI User` role. Entra/OAuth is
  official, but it is for the user's Azure tenant, not a consumer
  subscription. AmericanAI does not support it today.
- Key format: a resource key from the Azure portal; format not documented on
  the pages checked (unconfirmed).

## Base URL and endpoints

Base URL: `https://YOUR-RESOURCE-NAME.openai.azure.com/openai/v1/` or
`https://YOUR-RESOURCE-NAME.services.ai.azure.com/openai/v1/` (both accepted)
(https://learn.microsoft.com/en-us/azure/foundry/openai/api-version-lifecycle,
checked 2026-12-18). Optional `api-version` query, values `v1` or `preview`,
defaults to `v1`.

| Purpose | Method and path | Source (checked 2026-12-18) |
|---|---|---|
| Chat | `POST {endpoint}/openai/v1/chat/completions` | https://learn.microsoft.com/en-us/azure/foundry/openai/latest |
| Responses (recommended by Microsoft for Azure OpenAI models) | `POST {endpoint}/openai/v1/responses` | https://learn.microsoft.com/en-us/azure/foundry/openai/api-version-lifecycle |
| Streaming | `stream: true`; `stream_options.include_usage` supported (added in 2024-09-01-preview, carried into v1) | same |
| Models list | `GET {endpoint}/openai/v1/models`; retrieve `GET .../models/{model}` | https://learn.microsoft.com/en-us/rest/api/microsoft-foundry/azureopenai/models |
| Embeddings | `POST {endpoint}/openai/v1/embeddings` (path follows OpenAI; not checked on its own reference page, unconfirmed) | - |
| Rerank | none in Azure OpenAI v1 found (unconfirmed; Foundry may host Cohere rerank models with their own API) | - |
| Legacy (pre-v1) | `{endpoint}/openai/deployments/{deployment}/chat/completions?api-version=YYYY-MM-DD` (unconfirmed in this research) | - |

The `model` field in a request is the **deployment name** the user created,
not necessarily the model id ("Replace with your model deployment name")
(https://learn.microsoft.com/en-us/azure/foundry/openai/api-version-lifecycle,
checked 2026-12-18).

## OpenAI compatibility

Full for the operations the v1 API covers ("For the initial v1 GA API launch,
only a subset of the inference and authoring API capabilities are
supported"). Differences:

- `model` = deployment name.
- Auth header `api-key` in Microsoft's REST samples (the `authorization`
  header is also accepted).
- Azure-specific response extensions, e.g. `reasoning_content` on supported
  models, and `content_filter_results`
  (https://learn.microsoft.com/en-us/azure/foundry/openai/latest, checked 2026-12-18).
- Content filtering: a filtered prompt fails with HTTP 400, `code:
  content_filter`, `param: prompt`; a filtered completion returns 200 with
  `finish_reason: "content_filter"` and no content; streams can end early with
  that finish reason
  (https://learn.microsoft.com/en-us/azure/ai-services/openai/concepts/content-filter
  and https://learn.microsoft.com/en-us/azure/foundry/openai/concepts/content-streaming,
  checked 2026-12-18 via search summary).
- Non-OpenAI Foundry models (e.g. DeepSeek, Grok) can be called through v1
  chat completions "which support the v1 chat completions syntax".
- Response request-id header: `apim-request-id`.

## Model discovery

`GET /openai/v1/models` returns `data[]` of `id`, `object`, `created`,
`owned_by` only (https://learn.microsoft.com/en-us/rest/api/microsoft-foundry/azureopenai/models,
checked 2026-12-18). No context window, pricing, modalities or tool support.

Important: chat calls need the **deployment name**. Whether this endpoint
lists the resource's deployments or the base models available to it is not
stated (unconfirmed; the legacy equivalent listed base models). Listing
deployments officially goes through Azure Resource Manager (management API,
Entra token), which AmericanAI cannot call with an API key. So with key auth,
the owner must type deployment names in manually (`add_manual_model`).

Model input-token limits are published per model in
https://learn.microsoft.com/en-us/azure/foundry/foundry-models/concepts/models-sold-directly-by-azure
(referenced from the quota page; not checked in detail).

## Capabilities

From https://learn.microsoft.com/en-us/azure/foundry/openai/latest (checked 2026-12-18):

- Streaming: yes.
- Tools: yes (`tools`, `parallel_tool_calls`).
- Vision: per model (unconfirmed per model).
- JSON / structured output: yes, `response_format` `json_schema` and
  `json_object`.
- Reasoning: `reasoning_effort` (`none`, `minimal`, `low`, `medium`, `high`,
  `xhigh`; support varies by model).
- Embeddings: yes (OpenAI embedding models; path unconfirmed above).
- Rerank: not in Azure OpenAI (unconfirmed).

## Pricing and free tier

- Official pricing: https://azure.microsoft.com/en-us/pricing/details/cognitive-services/openai-service/
  (checked 2026-12-18; prices are rendered client-side and were not readable).
  Billing is through the Azure subscription.
- No Azure OpenAI-specific free tier on that page. Azure free accounts,
  student and Visual Studio subscriptions are limited to the "Free tier
  (Tier 0)" of quota and cannot request increases
  (https://learn.microsoft.com/en-us/azure/foundry/openai/quotas-limits,
  checked 2026-12-18). Azure free-account credit amounts were not confirmed
  here.

## Rate limits and usage info

From https://learn.microsoft.com/en-us/azure/foundry/openai/how-to/quota (checked 2026-12-18):

- Quota is TPM assigned per deployment (RPM derived from it), within a
  per-subscription, per-region (moving to per-subscription pool) quota.
  Quota tiers: Free (Tier 0) and Tiers 1-6
  (https://learn.microsoft.com/en-us/azure/foundry/openai/quotas-limits).
- Headers on every call: `x-ratelimit-limit-requests`,
  `x-ratelimit-limit-tokens`, `x-ratelimit-remaining-requests`,
  `x-ratelimit-remaining-tokens`, `x-ratelimit-reset-requests`,
  `x-ratelimit-reset-tokens`; on 429: **`retry-after-ms`** (milliseconds).
- 429 kinds, distinguished only by message: rate limit exceeded ("Requests to
  ... have been limited" / "Rate limit is exceeded"), system capacity
  throttling ("The service is temporarily unable to process your request" /
  "System is experiencing high demand"), temporary rate-limit adjustment
  (effective `x-ratelimit-limit-tokens` below configured TPM). All are
  retryable.
- Usage / quota API: Azure Resource Manager Usages API
  (`GET https://management.azure.com/subscriptions/{id}/providers/Microsoft.CognitiveServices/locations/{location}/usages?api-version=2024-10-01`)
  and Model Capacities API; both need an Entra token and a role such as
  Cognitive Services Usages Reader. Not usable with a resource API key.
  Billed token metrics are in Azure Monitor.
- Errors: 401 for invalid key, 403 for permission, 404 for unknown
  deployment, 400 `content_filter` - these specific codes were not confirmed
  on an Azure error-code page in this research (unconfirmed except
  `content_filter`). Error body: `code`, `message`, `param`, `type`,
  `inner_error` (https://learn.microsoft.com/en-us/rest/api/microsoft-foundry/azureopenai/models).
  There is no "credit exhausted" state in pay-as-you-go; a disabled or
  spending-limited Azure subscription error is unconfirmed.

## Status page

Azure status: https://azure.status.microsoft/en-us/status (lists "Azure OpenAI
Service", "Foundry Models", "Foundry Agent Service" per region; has an RSS
feed; "only used for widespread incidents") (checked 2026-12-18).
Per-subscription incidents are in Azure Service Health (portal).

## SDK

Microsoft's v1 guidance is to use the official OpenAI SDKs (Python, C#,
JavaScript, Go, Java) with `base_url` set to `.../openai/v1/`, plus
`azure-identity` packages for Entra token refresh
(https://learn.microsoft.com/en-us/azure/foundry/openai/api-version-lifecycle,
checked 2026-12-18). The older `AzureOpenAI()` client still exists.

## Integration notes for AmericanAI

- **Reuse `openai_compat`**: yes, with a new `ProviderKind::AzureOpenAi`
  (or document the Custom route). Needs:
  - a per-account base URL (no default; user's resource), e.g.
    `https://<resource>.openai.azure.com/openai/v1`;
  - an option to send the key as `api-key: <key>` instead of `Authorization:
    Bearer`. The reference says the `authorization` header is accepted, so the
    current adapter may work unchanged; test live before relying on it;
  - manual model entry of **deployment names**, since discovery does not
    reliably return them;
  - handle `finish_reason: "content_filter"` (empty output) and 400
    `content_filter` as a content refusal, not a network/server error.
- Entra ID (OAuth) and Usages API need a new `AuthMethod`; out of scope until
  then.
- Read `retry-after-ms` (milliseconds) in addition to `retry-after`.
- Recommended FailureClass mapping:
  - 429 (any message) -> `RateLimited` -> **Transient**; use `retry-after-ms`.
    Do not treat "quota" in an Azure 429 message as exhausted credit: Azure
    calls TPM allocations "quota", so the current keyword rule (`quota` ->
    QuotaExhausted) would wrongly take the account offline.
  - 401 / 403 -> `Auth` -> **AccountUnavailable**.
  - 404 (deployment not found) -> **ModelIncompatible**.
  - 400 `content_filter` -> **Fatal** for that request (switching account
    will not help; switching to a different provider might, but that is a
    policy decision).
  - 400 context length -> **ModelIncompatible**.
  - 500 / 503 -> **Transient**.
