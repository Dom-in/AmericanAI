# IBM watsonx.ai

## Summary

IBM watsonx.ai (the watsonx.ai Runtime on IBM Cloud) serves IBM Granite and third-party foundation models through a regional REST API at `https://{region}.ml.cloud.ibm.com/ml/v1/...`.

- **Auth is a two-step IAM flow:** an IBM Cloud API key is exchanged for a short-lived bearer token.
- **Every inference call needs a `project_id` or `space_id`.**
- Most `/ml/v1/text/*` endpoints need a `version=YYYY-MM-DD` query parameter.
- There is an OpenAI-shaped `POST /ml/v1/chat/completions`, but it is not a drop-in OpenAI API: there is no OpenAI `/models`, and it requires `project_id`.
- A Lite plan gives 300,000 tokens per month free.
- It is **not** in `ProviderKind` today.

Every fact below was checked on 2026-12-18 against the URL given next to it.

## Authentication

- Requests carry `Authorization: Bearer {IAM access token}`. Source: https://cloud.ibm.com/apidocs/watsonx-ai (checked 2026-12-18)
- The token comes from an API key. Source: https://cloud.ibm.com/apidocs/iam-identity-token-api (checked 2026-12-18)
  - Request: `POST https://iam.cloud.ibm.com/identity/token`, `Content-Type: application/x-www-form-urlencoded`, body `grant_type=urn:ibm:params:oauth:grant-type:apikey&apikey=<API key>`.
  - Response: `access_token`, `token_type` (`Bearer`), `expires_in` (seconds) and `expiration` (epoch).
- Exact token lifetime: unconfirmed from the reference. Read `expires_in` and refresh before it runs out.
- This is IBM's official programmatic access; no consumer login is involved. API key format: unconfirmed.

## Base URL and endpoints

Regional base URLs. Source: https://cloud.ibm.com/apidocs/watsonx-ai (checked 2026-12-18)

| Region | Base URL |
|---|---|
| Dallas | `https://us-south.ml.cloud.ibm.com` |
| Frankfurt | `https://eu-de.ml.cloud.ibm.com` |
| London | `https://eu-gb.ml.cloud.ibm.com` |
| Tokyo | `https://jp-tok.ml.cloud.ibm.com` |
| Sydney | `https://au-syd.ml.cloud.ibm.com` |
| Toronto | `https://ca-tor.ml.cloud.ibm.com` |
| Mumbai | `https://ap-south-1.aws.wxai.ibm.com` |

Endpoints. Source for all: https://cloud.ibm.com/apidocs/watsonx-ai (checked 2026-12-18)

| Purpose | Endpoint |
|---|---|
| Chat (native) | `POST /ml/v1/text/chat?version=YYYY-MM-DD`; body has `model_id` (alias `model`), `messages`, and `project_id` or `space_id` |
| Streaming (native) | `POST /ml/v1/text/chat_stream?version=...` (SSE) |
| Chat (OpenAI-shaped) | `POST /ml/v1/chat/completions`; body has `model`, `messages`, and `project_id` or `space_id`. `stream: true` returns SSE. No `version` parameter is listed for this operation (unconfirmed) |
| Models list | `GET /ml/v1/foundation_model_specs?version=...` (paged with `limit` up to 200 and `start`; `filters` supports `function_*`, `task_*`, `lifecycle_*` and more) |
| Embeddings | `POST /ml/v1/text/embeddings?version=...` |
| Rerank | `POST /ml/v1/text/rerank?version=...` |
| Deployed models | `POST /ml/v1/deployments/{id_or_name}/text/chat`, `/text/chat_stream`, `/chat/completions` |
| Model Gateway (separate product) | `POST https://{cluster_url}/ml/gateway/v1/chat/completions`, `GET /ml/gateway/v1/models` (OpenAI-format list across configured providers) |

## OpenAI compatibility

Partial. Source: https://cloud.ibm.com/apidocs/watsonx-ai (checked 2026-12-18)

- `/ml/v1/chat/completions` takes OpenAI-style `model`, `messages`, `tools`, `response_format` (`text`, `json_object` or `json_schema`), `include_reasoning`, `logit_bias`, `logprobs` and `stream`.
  - It **also requires** `project_id` or `space_id` in the body.
  - The response adds `model_id` and `model_version`.
- There is no OpenAI `GET /models` on `/ml/v1`. The OpenAI-format `/ml/gateway/v1/models` belongs to the separate Model Gateway feature.
- The error body is IBM's shape, not OpenAI's: `{"trace": "...", "errors": [{"code", "message", "more_info"}]}`. The Model Gateway uses OpenAI-style `{"error": {...}}`.

## Model discovery

`GET /ml/v1/foundation_model_specs` returns `resources[]`. Source: https://cloud.ibm.com/apidocs/watsonx-ai (checked 2026-12-18)

- `model_id`, `label`, `provider`, `short_description`.
- `input_tier` and `output_tier` (billing class such as `class_1`, `class_2`, `class_3` or `class_c1`, not a price).
- `model_limits.max_sequence_length` (input plus output tokens, which is the context window).
- `limits.<plan>.max_input_tokens` and `max_output_tokens`.
- `tasks[]`, `supported_languages`, and `lifecycle[]` (`available`, `deprecated`, `constricted`, `withdrawn`).
- **No per-token price.** Modalities and tool support are not explicit fields; a `function_*` filter exists (unconfirmed which function ids map to chat or tools).

## Capabilities

Source for all rows: https://cloud.ibm.com/apidocs/watsonx-ai (checked 2026-12-18)

| Capability | Status |
|---|---|
| Streaming | yes (`/text/chat_stream`, or `stream: true` on `/chat/completions`; usage is always included) |
| Tools | yes (`tools[]` with `type: function`) |
| Vision | unconfirmed (the chat message types weren't checked in detail) |
| JSON / structured output | yes: `response_format` `json_object` or `json_schema` |
| Reasoning | yes, on `/ml/v1/chat/completions`: `include_reasoning` returns `reasoning_content`; `reasoning_effort` accepts `low`, `medium` or `high` |
| Embeddings | yes |
| Rerank | yes |

## Pricing and free tier

- Plans. Source: https://www.ibm.com/docs/en/watsonx/saas?topic=cloud-watsonxai-runtime-plans (checked 2026-12-18)
  - **Lite** ("A free plan with limited capacity"): 300,000 foundation-model tokens per month, 20 CUH per month, and 2 inference requests per second. You cannot downgrade back to Lite.
  - **Essentials** (pay as you go): 8 requests per second.
  - **Standard** ($1,110 per month including 2,500 CUH): 8 requests per second.
  - Tokens are billed in resource units (1 RU = 1,000 tokens) by model tier. Per-model prices are on the "Supported foundation models" page.
- Marketing pricing page ("Free Toolbox playground": up to 300,000 tokens per month): https://www.ibm.com/products/watsonx-ai/pricing (checked 2026-12-18)
- What happens when the Lite monthly token allowance is used up (status code or message): unconfirmed.

## Rate limits and usage info

- Inference requests per second per plan: Lite 2, Essentials 8, Standard 8. Source: https://www.ibm.com/docs/en/watsonx/saas?topic=cloud-watsonxai-runtime-plans (checked 2026-12-18)
- Rate-limit response headers: unconfirmed; none are documented.
- Usage or balance API: none found in the watsonx.ai API reference (unconfirmed). Usage is billed through IBM Cloud.
- Error codes. Source: https://cloud.ibm.com/apidocs/watsonx-ai (checked 2026-12-18)
  - Rate limit: **429** with `errors[].code: "rate_limit"`. The docs also note that "429 and 503 errors may mean that the model is overloaded or unavailable, check the error description".
  - Auth: **401** (invalid or missing token), **403** (not authorized).
  - Other: **400**, **404**.
  - Outage: **503**, and 5xx in general.
  - Quota exhausted: unconfirmed.

## Status page

IBM Cloud status: https://cloud.ibm.com/status. Its content could not be read, so whether it lists watsonx.ai components is unconfirmed. Checked 2026-12-18.

## SDK

Python SDK, linked from the API reference: https://ibm.github.io/watsonx-ai-python-sdk/ (checked 2026-12-18). Package name and Node SDK: unconfirmed.

## Integration notes for AmericanAI

- **Adapter:** recommended is `openai_compat` for the wire format, plus a native shim.
  - Base URL `https://{region}.ml.cloud.ibm.com/ml/v1`, so chat goes to `.../chat/completions`.
  - Inject `project_id` into every request body. This needs a new per-account field.
  - Swap the stored IBM API key for an IAM token (cache it, refresh it before `expires_in`).
  - Override discovery to call `/ml/v1/foundation_model_specs?version=...&filters=...` and map `model_limits.max_sequence_length` to the context window.
  - In practice this is a small `watsonx` adapter that wraps `OpenAiCompatProvider`.
- **Auth:** the IBM Cloud API key fits `AuthMethod::ApiKey`. The token exchange happens inside the adapter; no new auth method is needed.
- **Errors:** parse IBM's `{"errors":[{"code","message"}]}` body. The existing `from_http` body search still works on raw text.
- **FailureClass mapping:**
  - 429 → RateLimited → Transient. Check `errors[].code`; a quota-type code would be AccountUnavailable, but none is documented.
  - 401 → Auth → AccountUnavailable. First retry once with a refreshed IAM token.
  - 403 → Auth → AccountUnavailable. This may also mean the project or space is wrong.
  - 404 → ModelNotFound.
  - 503 and 5xx → Server → Transient.
  - 400 → InvalidRequest, or ContextTooLong when the message matches.
