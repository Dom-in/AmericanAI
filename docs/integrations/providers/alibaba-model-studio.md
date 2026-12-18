# Alibaba Cloud Model Studio (DashScope / Qwen)

## Summary

Alibaba Cloud Model Studio (formerly accessed through "DashScope") serves Qwen
and third-party models (DeepSeek, Kimi, GLM, MiniMax) through an
OpenAI-compatible API and a native DashScope API. It is regional: Singapore,
US (Virginia), Germany (Frankfurt), Japan (Tokyo), Hong Kong and China
(Beijing). Each region has its own endpoint, API key and model list. New
endpoints are workspace-specific hosts; the older `dashscope-intl` and
`dashscope` domains still work.

All facts below checked 2026-12-18 unless marked "unconfirmed".

## Authentication

- `Authorization: Bearer $DASHSCOPE_API_KEY`.
  Source: https://www.alibabacloud.com/help/en/model-studio/compatibility-of-openai-with-dashscope, checked 2026-12-18.
- Keys are bound to a region: "Using a key from one region against another
  region's endpoint returns HTTP 401 with `invalid_api_key`" (same source), and
  "Each region has its own access domain, API Key, and model list, which cannot
  be used across regions" (https://www.alibabacloud.com/help/en/model-studio/regions/, checked 2026-12-18).
- Key format: not documented on the pages checked (unconfirmed).
- OAuth: not used for the model API. Alibaba Cloud AccessKey/RAM credentials are
  used for the separate billing OpenAPI (see below), not for inference.

## Base URL and endpoints

OpenAI-compatible base, pattern
`https://{WorkspaceId}.<region>.maas.aliyuncs.com/compatible-mode/v1`
with regions `ap-southeast-1` (Singapore), `cn-beijing`, `us-east-1`,
`eu-central-1`, `ap-northeast-1`, `cn-hongkong`.
Source: https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions, checked 2026-12-18.

Legacy domains that "still work as usual" but are no longer recommended:
`https://dashscope-intl.aliyuncs.com` (Singapore), `https://dashscope.aliyuncs.com`
(Beijing), `https://cn-hongkong.dashscope.aliyuncs.com` (Hong Kong). With the
compatible-mode path these become e.g.
`https://dashscope-intl.aliyuncs.com/compatible-mode/v1`.
Sources: https://www.alibabacloud.com/help/en/model-studio/compatibility-of-openai-with-dashscope
and https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions, checked 2026-12-18.
(One page lists an `ap-southeast-1` host under its Beijing heading, an apparent
documentation error; the `cn-beijing` host is used elsewhere.)

- Chat and streaming: `POST {base}/chat/completions`.
- Embeddings: `POST {base}/embeddings` (e.g. `text-embedding-v4`,
  `qwen3.7-text-embedding`). Source:
  https://help.aliyun.com/en/model-studio/embedding-interfaces-compatible-with-openai, checked 2026-12-18.
- Rerank: OpenAI-compatible text rerank at
  `https://{WorkspaceId}.cn-beijing.maas.aliyuncs.com/compatible-api/v1/reranks`;
  native DashScope (text and multimodal) at
  `.../api/v1/services/rerank/text-rerank/text-rerank`. Examples are Beijing
  only; other regions unconfirmed. Source:
  https://help.aliyun.com/en/model-studio/rerank, checked 2026-12-18.
- Responses API: documented separately
  (https://www.alibabacloud.com/help/en/model-studio/compatibility-with-openai-responses-api, not opened).
- Models list: **not documented** (see Model discovery).

## OpenAI compatibility

Partial (broad). Source unless noted:
https://www.alibabacloud.com/help/en/model-studio/qwen-api-via-openai-chat-completions, checked 2026-12-18.

- Supported: `messages`, `temperature`, `top_p`, `presence_penalty`, `n`
  (limited), `max_tokens`, `seed`, `stream`, `stop`, `tools`, `tool_choice`,
  `parallel_tool_calls`, `response_format`, `stream_options`.
- `tool_choice`: "Qwen series models do not currently support `required`".
- `system` only as `messages[0]`; the last message must be `user`
  (https://www.alibabacloud.com/help/en/model-studio/compatibility-of-openai-with-dashscope, checked 2026-12-18).
- `stream_options` must not be sent on non-streaming requests ("Do not pass
  `stream_options` in non-streaming requests").
- Thinking: `enable_thinking` (top-level boolean in raw HTTP); reasoning in
  `reasoning_content`.
- Vision: `image_url` (URL or base64), plus `input_audio`, `video`, `video_url`
  parts; `max_pixels` / `min_pixels` extensions.

## Model discovery

No list-models endpoint is documented for `compatible-mode/v1`; the docs point
to a model list page instead. Checked 2026-12-18 (search of alibabacloud.com
and help.aliyun.com). Whether `GET {base}/models` answers is unconfirmed.

## Capabilities

- Streaming: yes; usage in final chunk with empty `choices` when
  `include_usage` is set.
- Tools: yes (function type only; streaming tool calls on supported models).
- Vision: yes on VL / Omni models.
- JSON / structured output: `json_object` and `json_schema` (`strict`
  recommended `true`).
- Reasoning: yes (`enable_thinking`, `reasoning_content`).
- Embeddings: yes. Rerank: yes (`qwen3-rerank`, `qwen3-vl-rerank` native only).

Sources: as cited in the sections above, checked 2026-12-18.

## Pricing and free tier

- Official pricing: https://www.alibabacloud.com/help/en/model-studio/model-pricing
  (USD per million tokens for international regions). Examples, Singapore:
  `qwen-flash` $0.05 input / $0.40 output (≤256K); `qwen-plus` $0.40 input,
  $1.20 output non-thinking / $4 thinking; `qwen-max` $1.60 / $6.40. Some
  models price by input-length tier, and the whole request is billed at that
  tier. Checked 2026-12-18.
- Free quota: new users get a per-model quota, "typically 1 million tokens",
  valid "90 days", **Singapore region only** ("other regions have no free
  quota"). With the **Free Quota Only** setting enabled, calls stop with HTTP
  403 `AllocationQuota.FreeTierOnly` when exhausted; with it disabled (the
  default), usage continues and is billed pay-as-you-go.
  Source: https://www.alibabacloud.com/help/en/model-studio/new-free-quota, checked 2026-12-18.

## Rate limits and usage info

- Account-level limits per model (RPM and TPM), aggregated across RAM users,
  workspaces and keys; some flagship models use spend-based dynamic TPM tiers;
  per-second enforcement (RPM/60, TPM/60) can throttle bursts.
  Source: https://www.alibabacloud.com/help/en/model-studio/rate-limit, checked 2026-12-18.
- Rate-limit response headers: "The page does not document any" (unconfirmed).
- Usage / balance API: not available with the Model Studio API key. Alibaba
  Cloud's Billing OpenAPI has `QueryAccountBalance` (BssOpenApi 2017-12-14,
  RPC signature with AccessKey and RAM permission).
  Source: https://www.alibabacloud.com/help/en/user-center/developer-reference/api-bssopenapi-2017-12-14-overview
  (search result, checked 2026-12-18; reference page not opened). Free-quota
  remaining is visible only in the console.

Error codes (source: https://www.alibabacloud.com/help/en/model-studio/error-code
and https://www.alibabacloud.com/help/en/model-studio/rate-limit, checked 2026-12-18):

| Situation | HTTP | Code / message |
|-----------|------|----------------|
| Invalid key or wrong region | 401 | `InvalidApiKey` / `invalid_api_key` |
| Overdue payment / insufficient balance | 403 | `Arrearage` |
| Free quota exhausted (Free Quota Only on) | 403 | `AllocationQuota.FreeTierOnly`; also `AccessDenied` "free quota of the model is exhausted" |
| RPM limit | 429 | `Throttling.RateQuota`, "Requests rate limit exceeded" |
| TPM limit | 429 | "Allocated quota exceeded" / "You exceeded your current quota" |
| Burst protection | 429 | "Request rate increased too quickly" |
| Dynamic throttling / capacity | 429 | `Throttling.ResourceExhausted`, `Throttling.ServiceOverloaded` |
| Model not found | 404 | `ModelNotFound` |
| Context too long | 400 | `context_length_exceeded` |
| Content inspection | 400 (unconfirmed) | `DataInspectionFailed` |
| Server error / outage | 5xx | `InternalError`, `ServiceUnavailable` |

## Status page

No Model Studio-specific status page was found. Alibaba Cloud has a general
Health Status / Service Health Dashboard; see
https://www.alibabacloud.com/help/en/support/latest/support-plan-service-health-dashboard
(search result, checked 2026-12-18; exact dashboard URL unconfirmed). In-console
model monitoring and alerts exist (https://help.aliyun.com/en/model-studio/model-alert).

## SDK

The docs show the OpenAI SDKs (Python, Node) with `base_url` set to the
compatible-mode URL; the native DashScope SDK also exists (name `dashscope`,
unconfirmed on the pages checked).

## Integration notes for AmericanAI

- **Adapter:** reuse `openai_compat`. The base URL needs the user's
  **workspace ID and region**, so a fixed `default_base_url` does not fit.
  Options: default to the legacy, still-working
  `https://dashscope-intl.aliyuncs.com/compatible-mode/v1` (Singapore) and
  `https://dashscope.aliyuncs.com/compatible-mode/v1` (Beijing), or ask for
  region + workspace ID and build
  `https://{WorkspaceId}.{region}.maas.aliyuncs.com/compatible-mode/v1`.
- **Regional selection:** the region decides "the access point and data
  storage location", and "user static data always remains in the selected
  region"; the deployment scope (e.g. Global vs EU vs US) "determines where
  inference is executed" (https://www.alibabacloud.com/help/en/model-studio/regions/,
  checked 2026-12-18). Show the region in the account form; a wrong region
  shows up as 401.
- **Discovery:** no documented models endpoint; treat as "models entered
  manually" with a chat-based connection test, unless `/models` is confirmed live.
- **Request shaping:** do not send `stream_options` without `stream: true`
  (the adapter currently sets it only when streaming, which is correct); avoid
  `tool_choice: "required"` for Qwen.
- **FailureClass mapping:**
  - 401 `InvalidApiKey` → `Auth` → `AccountUnavailable`.
  - 403 `Arrearage`, `AllocationQuota.FreeTierOnly`, `AccessDenied` (free
    quota) → better as `QuotaExhausted`; today 403 maps to `Auth`, which gives
    the same class (`AccountUnavailable`) but a misleading message.
  - 429 TPM messages contain "quota" ("Allocated quota exceeded", "You
    exceeded your current quota"). The current `from_http` treats any 429
    mentioning "quota" as `QuotaExhausted`, which would wrongly take the
    account offline for what is a one-minute rate limit. For this kind, map
    429 → `RateLimited` (`Transient`) unless the code is a billing code.
  - 429 `Throttling.ResourceExhausted` / `ServiceOverloaded` → `Transient`.
  - 404 `ModelNotFound` → `ModelIncompatible`.
  - 400 `context_length_exceeded` → `ContextTooLong` (matched by "context_length").
  - 5xx → `Transient`.
- **Account requirements:** the pages checked do not state real-name
  verification rules for the international site or the mainland
  (aliyun.com) site (unconfirmed).
