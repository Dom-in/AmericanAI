# Baidu Qianfan (ERNIE)

## Summary

Baidu AI Cloud's Qianfan platform serves ERNIE models plus third-party models
(DeepSeek, Qwen, Kimi and others) through its "V2" API at
`https://qianfan.baidubce.com/v2`. The V2 chat API follows the Chat
Completions request shape (messages, tools, response_format, stream_options)
and uses a bearer API key. V2 also has a models list (with prices,
modalities, context length and feature tags), embeddings and rerank. A
separate "Token Plan" subscription and a Coding Plan use dedicated keys and
endpoints. The platform is operated from mainland China.

All facts below checked 2026-12-18 unless marked "unconfirmed".

## Authentication

- `Authorization: Bearer <API Key>`; "在 HTTP 请求 Header 中，将字符串`Bearer`和
  …`API Key`值拼接，添加到`Authorization`" (concatenate `Bearer` and the API key
  into the `Authorization` header).
- Key format example: `bce-v3/ALTAK-*****************/2d7*****************`
  (prefix `bce-v3/ALTAK-`). Created in the console under 安全认证 → API Key,
  product 千帆ModelBuilder, scoped to all or specific V2 app IDs. "该值永久有效"
  (the value is permanently valid). API call permission is enabled by default.
  Source: https://cloud.baidu.com/doc/qianfan-api/s/ym9chdsy5, checked 2026-12-18.
- The older `aip.baidubce.com` APIs used API Key + Secret Key exchanged for an
  `access_token`; that is not needed for V2 (search result summary, checked
  2026-12-18; legacy details unconfirmed).
- OAuth: none for API use. Consumer ERNIE Bot / Wenxiaoyan logins must not be used.

## Base URL and endpoints

Base: `https://qianfan.baidubce.com/v2`. Source:
https://cloud.baidu.com/doc/qianfan-api/s/3m7of64lb, checked 2026-12-18.

- Chat (and streaming with `stream: true`): `POST https://qianfan.baidubce.com/v2/chat/completions`
  (https://cloud.baidu.com/doc/qianfan-api/s/3m7of64lb).
- Models list: `GET https://qianfan.baidubce.com/v2/models`
  (https://cloud.baidu.com/doc/qianfan-api/s/Amwbl43sp).
- Embeddings: `POST https://qianfan.baidubce.com/v2/embeddings`
  (https://cloud.baidu.com/doc/qianfan-api/s/qmwbl45cf).
- Rerank: `POST https://qianfan.baidubce.com/v2/rerank`
  (https://cloud.baidu.com/doc/qianfan-api/s/nmwbl45e2).
- Vision understanding has its own page:
  https://cloud.baidu.com/doc/qianfan-api/s/ymwbl48ky (not opened).

All checked 2026-12-18.

Token Plan 个人版 (personal subscription) uses dedicated URLs:
`https://qianfan.baidubce.com/v2/tokenplan/personal` (OpenAI-compatible) and
`https://qianfan.baidubce.com/anthropic/tokenplan/personal`, with a dedicated
key. Source: https://cloud.baidu.com/doc/qianfan/s/Dmrabu8b6, checked 2026-12-18.

## OpenAI compatibility

Partial (close in shape, not claimed). The chat reference "never states that
the API is OpenAI compatible", but it uses `messages`, `tools`, `tool_choice`
(`none`/`auto`/`required`/named), `parallel_tool_calls`, `response_format`
(`text`/`json_object`/`json_schema`), `stream_options.include_usage`, and ends
streams with `data: [DONE]`. Source: https://cloud.baidu.com/doc/qianfan-api/s/3m7of64lb, checked 2026-12-18.

Differences:

- Extra parameters: `enable_thinking`, `thinking` object, `thinking_budget`,
  `thinking_strategy`, `reasoning_effort` (`high`/`max`; `low`/`medium` map to
  `high`), `penalty_score`, `repetition_penalty`, `web_search`,
  `stream_options.chunk_include_usage`.
- `reasoning_content` is listed on the non-streaming message; the streaming
  `delta` schema does not list it (unconfirmed whether it streams).
- Vision input uses a separate API page; the chat page's `content` schema does
  not document `image_url` parts (unconfirmed).
- Errors: JSON with `code`, `message`, `type` (and `id`), with Qianfan-specific
  codes. **"Model not found" is HTTP 401**, not 404.
  Source: https://cloud.baidu.com/doc/qianfan-api/s/Om9b4yj3w, checked 2026-12-18.

## Model discovery

Yes, and rich. `GET /v2/models` returns per model: `id`, `context_length`
(input + output + chain of thought), `max_tokens`, `max_completions_tokens`,
`prompt_tokens`, a `pricing` object (`prompt`, `completion`, `cache`, plus
`image`, `video`, `web_search`) **in CNY (元) per 1K tokens** (fixed string or
tiered array), an `architecture` object (`modality`, `input_modalities`,
`output_modalities`), and a `features` tag list (e.g. `function_call`,
`structured_output`, `prompt_caching`, `web_search`, `fim_completion`).
Source: https://cloud.baidu.com/doc/qianfan-api/s/Amwbl43sp, checked 2026-12-18.

## Capabilities

- Streaming: yes; usage only when `stream_options.include_usage=true`.
- Tools: yes (`features` contains `function_call` for supporting models).
- Vision: via VL models and the vision-understanding API (details unconfirmed).
- JSON / structured output: `json_object`, `json_schema`.
- Reasoning: yes (`thinking`, `enable_thinking`, `reasoning_content`).
- Embeddings: yes (`embedding-v1`, `bge-large-zh/en`, `tao-8k`, `Qwen3-Embedding-*`).
- Rerank: yes (`bce-reranker-base`).

Sources: pages cited above, checked 2026-12-18.

## Pricing and free tier

- Pricing: per model in the `/v2/models` response (CNY per 1K tokens) and on
  the console model pages. A dedicated current price page was not located
  (unconfirmed).
- New-user free quota: from 2025-10-24, after accepting the user agreement,
  each of 17 listed models (ERNIE-4.5-Turbo variants, ERNIE-X1-Turbo-32K,
  DeepSeek, Kimi-K2-Instruct, Qwen3, bge, …) gets 1,000,000 tokens valid for 3
  months, online inference only (not batch). Behaviour after exhaustion is not
  stated. Source: https://cloud.baidu.com/doc/qianfan/s/Imi2rpirg, checked 2026-12-18.
- Billing modes (post-paid per 1K tokens, token packs, purchased TPM/RPM
  quota units) are described in a community post, not official docs (unconfirmed).
- Token Plan 个人版: monthly quota; "仅限在兼容的AI编程和智能体工具中交互式使用，
  不可用于自动化脚本或应用后端" (only for interactive use in compatible AI coding
  and agent tools; not for automated scripts or application backends).
  Source: https://cloud.baidu.com/doc/qianfan/s/Dmrabu8b6, checked 2026-12-18.

## Rate limits and usage info

- Limits are RPM / TPM (input and output TPM separately) per cloud account,
  plus per-app-ID QPS and cluster-level limits; see error codes. Default
  numbers: unconfirmed.
- Rate-limit response headers: not documented (unconfirmed).
- Usage / balance API: none found for the API key (unconfirmed). Free-quota
  remaining is shown in the console.

Error codes (source: https://cloud.baidu.com/doc/qianfan-api/s/Om9b4yj3w, checked 2026-12-18):

| Situation | HTTP | `code` |
|-----------|------|--------|
| Bad / expired token | 401 | `invalid_iam_token` |
| No permission for app ID | 401 | `invalid_appid` |
| Model missing or not permitted | **401** | `invalid_model` |
| Account overdue (balance < 0) | 403 | `account_overdue` |
| Model offline | 403 | `model_offline` |
| Unsafe content | 403 | `system_unsafe`, `user_setting_unsafe`, `functions_unsafe` |
| Input too long | 400 | `tokens_too_long`, `characters_too_long` |
| Rate limit (account) | 429 | `rpm_rate_limit_exceeded`, `tpm_rate_limit_exceeded`, `input_tpm_…`, `output_tpm_…`, `user_rate_limit_exceeded` |
| Capacity (cluster) | 429 | `cluster_rate_limit_exceeded`, `cluster_rpm_…`, `cluster_tpm_…` |
| Coding Plan quota windows | 429 | `coding_plan_hour_/week_/month_quota_exceeded` (type `quota_exceeded`) |
| Server error | 500 | `internal_error`, `dispatch_internal_error` |

## Status page

No public status page found (unconfirmed). Checked 2026-12-18.

## SDK

Baidu documents SDK use of Chat V2 for Python, Go, Java and Node.js with
minimum versions (https://cloud.baidu.com/doc/WENXINWORKSHOP/s/Wm3fhy2vb,
via search result, checked 2026-12-18; page not opened). The OpenAI SDK with
`base_url=https://qianfan.baidubce.com/v2` is shown in community posts, not
in the official pages checked (unconfirmed).

## Integration notes for AmericanAI

- **Adapter:** reuse `openai_compat` with base `https://qianfan.baidubce.com/v2`
  for chat and streaming. A native adapter is not required for chat.
- **Discovery needs a Qianfan-specific parser.** The existing `parse_model`
  treats `pricing.prompt` / `pricing.completion` as **USD per token** (the
  OpenRouter convention) and multiplies by 1e6. Qianfan's values are **CNY per
  1K tokens**, so a price of "0.004" would be recorded as $4,000 per MTok.
  Before enabling this kind, either skip Qianfan pricing or convert it
  (×1000 to per-MTok, and keep the currency as CNY; the gateway has no
  currency field today). Also map `architecture.input_modalities` → vision and
  `features` (`function_call`, `structured_output`) → capabilities.
  `context_length` is already read.
- **FailureClass mapping (match on `code`, not only HTTP status):**
  - 401 `invalid_model` → `ModelNotFound` → `ModelIncompatible`. Today any 401
    maps to `Auth`, which would wrongly take the whole account offline for a
    typo in a model name.
  - 401 `invalid_iam_token`, `invalid_appid` → `Auth` → `AccountUnavailable`.
  - 403 `account_overdue` → `QuotaExhausted` → `AccountUnavailable`.
  - 403 `model_offline` → `ModelNotFound` → `ModelIncompatible`.
  - 403 `*_unsafe` → `InvalidRequest` → `Fatal`.
  - 400 `tokens_too_long` / `characters_too_long` → `ContextTooLong`
    (message "Prompt tokens too long" is not in the current needle list).
  - 429 `rate_limit_exceeded` codes → `RateLimited` → `Transient`.
  - 429 `quota_exceeded` (plan windows) → `QuotaExhausted`.
  - 500 → `Transient`.
- **Do not offer Token Plan 个人版 keys or endpoints**: the terms exclude use
  from application backends.
- **Region and account requirements:** the V2 API host is in mainland China;
  data is processed there (no other region found for V2, unconfirmed). Baidu's
  account FAQ describes individual and enterprise real-name verification
  (https://cloud.baidu.com/doc/UserGuide/s/xkinzg3m1, checked 2026-12-18) but
  the pages checked do not state that it is mandatory for API calls
  (unconfirmed). A Baidu international site exists (intl.cloud.baidu.com);
  whether it serves the V2 API is unconfirmed.
