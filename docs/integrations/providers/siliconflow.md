# SiliconFlow

## Summary

SiliconFlow (SiliconCloud) hosts open-weight chat, embedding, reranker, image,
video and speech models behind an OpenAI-compatible API. It runs **two
separate platforms with separate accounts, keys and docs**:

| | International | China (mainland) |
|---|---|---|
| API base | `https://api.siliconflow.com/v1` | `https://api.siliconflow.cn/v1` |
| Docs | https://docs.siliconflow.com | https://docs.siliconflow.cn |
| Console / pricing | https://cloud.siliconflow.com | https://cloud.siliconflow.cn (prices in CNY) |

Sources: https://docs.siliconflow.com/en/api-reference/models/get-model-list
and https://docs.siliconflow.cn/docs/api/models-get (both checked 2026-12-18).
Status: **active** (both).

Whether a key from one platform works on the other is not documented. Treat
them as separate accounts: **unconfirmed**.

## Authentication

- Header: `Authorization: Bearer <API key>` on both platforms. Sources:
  https://docs.siliconflow.com/en/faqs/error-code,
  https://docs.siliconflow.cn/cn/api-reference/chat-completions/chat-completions
  (checked 2026-12-18)
- The key format is not documented: **unconfirmed**.
- China: some models, and **all free models**, require real-name verification
  (实名认证) on the account. Without it the API returns 403. Source:
  https://docs.siliconflow.cn/cn/userguide/faqs/rate-limit-and-upgradation,
  https://docs.siliconflow.cn/cn/userguide/faqs/error-code (checked 2026-12-18)
- No OAuth for API use.

## Base URL and endpoints

| Purpose | International | China | Source (checked 2026-12-18) |
|---|---|---|---|
| Chat | `POST https://api.siliconflow.com/v1/chat/completions` | `POST https://api.siliconflow.cn/v1/chat/completions` | https://docs.siliconflow.com/en/api-reference/chat-completions/chat-completions ; https://docs.siliconflow.cn/cn/api-reference/chat-completions/chat-completions |
| Streaming | same, `stream: true` (SSE, ends `data: [DONE]`) | same | same |
| Anthropic-style messages | `/v1/messages` | `/v1/messages` (listed in the API manual) | https://docs.siliconflow.com/en/api-reference/chat-completions/messages ; https://docs.siliconflow.cn/docs/api/messages-post |
| Models list | `GET /v1/models` | `GET /v1/models` | https://docs.siliconflow.com/en/api-reference/models/get-model-list ; https://docs.siliconflow.cn/docs/api/models-get |
| Embeddings | `POST /v1/embeddings` | `POST /v1/embeddings` | https://docs.siliconflow.com/en/api-reference/embeddings/create-embeddings ; https://docs.siliconflow.cn/docs/api/embeddings-post |
| Rerank | `POST /v1/rerank` | `POST https://api.siliconflow.cn/v1/rerank` | https://docs.siliconflow.com/en/api-reference/rerank/create-rerank ; https://docs.siliconflow.cn/docs/api/rerank-post |
| User info / balance | `GET /v1/user/info` | not listed in the China API manual: **unconfirmed** | https://docs.siliconflow.com/en/api-reference/userinfo/get-user-info |

## OpenAI compatibility

**Partial; mostly compatible.** The chat schema follows OpenAI's, with
SiliconFlow extensions (checked 2026-12-18, chat reference pages above):

- Extras: `enable_thinking` (switch hybrid models between reasoning and
  non-reasoning) and `thinking_budget` (128–32768); reasoning is returned in
  `reasoning_content`; `top_k`, `min_p`.
- `tools`: up to 128 functions.
- `response_format`: `text`, `json_object`, `json_schema`.
- `stream_options` / `include_usage` is **not documented** on either chat
  reference: **unconfirmed**. It is unknown whether the server ignores it or
  rejects it, and whether streamed responses carry usage.
- Error bodies are **not** OpenAI-shaped. The example is
  `{"code":20012,"message":"Model does not exist. Please check it carefully.","data":null}`
  returned with HTTP 400. Source: https://docs.siliconflow.com/en/faqs/error-code (checked 2026-12-18)

## Model discovery

Yes, but minimal. `GET /v1/models` takes optional `type` (text, image, audio,
video) and `sub_type` (chat, embedding, reranker, text-to-image, image-to-image,
speech-to-text, text-to-video) filters. Each item has only `id`, `object`,
`created`, `owned_by`. There is no context window, price, modality or tool
flag. Sources: https://docs.siliconflow.com/en/api-reference/models/get-model-list,
https://docs.siliconflow.cn/docs/api/models-get (checked 2026-12-18)

Without a filter the list includes image, audio and video models. Call
`/v1/models?sub_type=chat` for chat.

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes | chat reference; https://docs.siliconflow.com/en/faqs/stream-mode |
| Tools | yes, per model | https://docs.siliconflow.com/en/userguide/guides/function-calling |
| Vision | yes, per model | https://docs.siliconflow.com/en/userguide/capabilities/vision |
| JSON / structured | `json_object`, `json_schema` | https://docs.siliconflow.com/en/userguide/guides/json-mode |
| Reasoning | yes (`reasoning_content`, `enable_thinking`, `thinking_budget`) | https://docs.siliconflow.com/en/userguide/capabilities/reasoning |
| Embeddings | yes | embeddings reference |
| Rerank | yes | rerank reference |

## Pricing and free tier

- Pricing: per model in the model marketplace, https://cloud.siliconflow.com/models
  (international) and https://cloud.siliconflow.cn/models (China); referenced
  from the rate-limit pages (checked 2026-12-18).
- **Free models (China, documented):** some models are free to call and the
  bill shows cost 0. Using any free model requires real-name verification.
  Free models have fixed rate limits. Source:
  https://docs.siliconflow.cn/cn/userguide/faqs/rate-limit-and-upgradation
  (checked 2026-12-18). The docs also mention "gifted" balance (赠送金额) as
  part of monthly spend, but no sign-up bonus amount is documented:
  **unconfirmed**.
- International: free models or credits are not documented on the pages
  fetched: **unconfirmed**.
- Which models are free can change; this is not a "free forever" guarantee.

## Rate limits and usage info

- Limits are set per account and per model, not per key. Metrics are RPM, RPH,
  RPD, TPM, TPD, IPM and IPD. The tier (L0–L5) depends on monthly spend
  (China thresholds ¥50/¥200/¥2,000/¥5,000/¥10,000). Some models now use
  "dynamic rate limiting" based on load, outside the tiers. Sources:
  https://docs.siliconflow.cn/cn/userguide/faqs/rate-limit-and-upgradation,
  https://docs.siliconflow.com/cn/userguide/rate-limits/rate-limit-and-upgradation
  (checked 2026-12-18)
- 429 body text: "Request was rejected due to rate limiting. If you want more,
  please contact contact@siliconflow.com" (`.cn` on the China platform). Same
  sources.
- Rate-limit response headers: none documented (**unconfirmed**).
- Balance API (international): `GET https://api.siliconflow.com/v1/user/info`
  returns `data.balance`, `data.chargeBalance`, `data.totalBalance` (strings;
  currency not stated) and `data.status`. Source:
  https://docs.siliconflow.com/en/api-reference/userinfo/get-user-info
  (checked 2026-12-18)

Error codes (https://docs.siliconflow.com/en/faqs/error-code,
https://docs.siliconflow.cn/cn/userguide/faqs/error-code, checked 2026-12-18):

| HTTP | Meaning |
|---|---|
| 400 | bad parameters; **also unknown model** (body `code` 20012) |
| 401 | API key not set correctly |
| 402 | account in arrears, top up (China FAQ; not in the international FAQ) |
| 403 | insufficient permission, most often the model needs real-name verification |
| 429 | rate limit (message says which: RPM/RPD/TPM/TPD/IPM/IPD) |
| 503 / 504 | high load; retry, or use streaming |
| 500 | unknown server error |

## Status page

None found on either docs site; `status.siliconflow.com` and
`status.siliconflow.cn` did not respond (checked 2026-12-18): **unconfirmed**.

## SDK

The docs use the OpenAI SDK. No SiliconFlow-specific LLM SDK is listed:
**unconfirmed**.

## Integration notes for AmericanAI

- **Adapter:** `openai_compat`. Add **two catalogue entries** (or one kind with
  a region choice), because accounts and keys are separate:
  `https://api.siliconflow.com/v1` and `https://api.siliconflow.cn/v1`.
- **Discovery:** request `/models?sub_type=chat`. The adapter currently calls
  bare `/models`, which also returns image, audio and video models; those would
  be offered as chat models. No context or price data is returned, so cost
  stays unknown unless the owner enters prices (China prices are in CNY, so
  convert carefully).
- **Streaming usage:** `stream_options` is undocumented. Verify on a live
  account that it is accepted and that usage arrives; otherwise streamed
  requests record no tokens.
- **Error classification gaps:**
  - Unknown model is HTTP 400 code 20012, which `from_http` classes as
    `InvalidRequest` (Fatal). It should be `ModelNotFound`
    (ModelIncompatible). Match `20012` or "Model does not exist".
  - 403 for real-name verification is classed as `Auth` (AccountUnavailable).
    That is acceptable, but the health message should tell the user to verify
    their identity in the SiliconFlow console, not to change the key.
  - 402 arrears → QuotaExhausted, which is correct.
- Recommended `FailureClass`: 401 → AccountUnavailable; 402 →
  AccountUnavailable; 403 → AccountUnavailable (or ModelIncompatible if only
  some models need verification and others work: real-name verification is
  per account, but only some models require it); 400 code 20012 →
  ModelIncompatible; 429 → Transient; 503/504/500 → Transient; other 400 →
  Fatal.
