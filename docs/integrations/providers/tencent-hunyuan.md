# Tencent Hunyuan

## Summary

Tencent's Hunyuan models (current names `hy4`, `hy4-flash`, `hy3`, Hy-MT
translation models) are served through Tencent Cloud's TokenHub model
platform, which is compatible with both the OpenAI Chat Completions API and
the Anthropic Messages API. TokenHub has two independent sites: Guangzhou
(mainland China) and Singapore (global). Hunyuan's own "OpenAI-compatible
interface" documentation page now points at TokenHub. TokenHub also serves
third-party models.

All facts below checked 2026-12-18 unless marked "unconfirmed".

## Authentication

- OpenAI Chat / Responses paths: `Authorization: Bearer YOUR_API_KEY`.
  Anthropic Messages path: `x-api-key: YOUR_API_KEY`.
  Source: https://cloud.tencent.com/document/product/1823/130079, checked 2026-12-18.
- Keys are TokenHub API keys from `console.cloud.tencent.com/tokenhub/apikey`;
  requests without a valid key get HTTP 401.
  Source: https://cloud.tencent.com/document/product/1823/130078, checked 2026-12-18.
- Guangzhou and Singapore keys do not work across sites ("API Key 不互通").
  Source: https://cloud.tencent.com/document/product/1823/130079, checked 2026-12-18.
- Key format: not documented (unconfirmed). Error code 401005 mentions CAM or
  custom signatures, so TokenHub also accepts signed CAM credentials; the
  details were not researched (unconfirmed).
- OAuth: none for API use. Consumer Yuanbao app logins must not be used.

## Base URL and endpoints

| Site | Base | Backup domain |
|------|------|---------------|
| Guangzhou (mainland China scheduling) | `https://tokenhub.tencentmaas.com` | `https://tokenhub.tencentmaas.cn` |
| Singapore (global scheduling) | `https://tokenhub-intl.tencentmaas.com` | `https://tokenhub-intl.tencentmaas.cn` |

"不支持跨地域、跨站点调用服务" (cross-region and cross-site calls are not supported).
Source: https://cloud.tencent.com/document/product/1823/130078, checked 2026-12-18.

Endpoints (source: https://cloud.tencent.com/document/product/1823/130079, checked 2026-12-18):

- Chat and streaming: `POST /v1/chat/completions`.
- Responses: `POST /v1/responses` (not all models).
- Anthropic Messages: `POST /v1/messages`.
- Models list: `GET /v1/models`.
- Embeddings: Kinfra embedding models are listed
  (https://cloud.tencent.com/document/product/1823/130078), endpoint path not
  given on the pages checked (unconfirmed).
- Rerank: not found (unconfirmed).

The older Hunyuan OpenAI-compatible base `https://api.hunyuan.cloud.tencent.com/v1`
appears in search results and third-party guides, but the current Hunyuan
OpenAI-compatibility page (https://cloud.tencent.com/document/product/1729/111007,
checked 2026-12-18) shows `https://tokenhub.tencentmaas.com/v1`. Whether the
old host still serves requests is unconfirmed.

## OpenAI compatibility

Full for Chat Completions per the vendor: "所有模型统一兼容 OpenAI Chat
Completions API 与 Anthropic Messages API 两种协议" (all models are compatible
with both). Hy-MT models support Chat Completions only.
Source: https://cloud.tencent.com/document/product/1823/130079, checked 2026-12-18.

Supported and differing parameters (source:
https://cloud.tencent.com/document/product/1729/111007, checked 2026-12-18):

- `tools`, `tool_choice` (`none`/`auto`/`required`/named), `parallel_tool_calls`.
- `response_format`: `text`, `json_object`, `json_schema`.
- `stream_options.include_usage`.
- Thinking: `thinking` (`enabled`/`disabled`/`adaptive`, `budget_tokens`),
  `enable_thinking`, `thinking_budget`, `reasoning_effort`, `reasoning_split`;
  support varies by model.
- `top_k`, `repetition_penalty`, `modalities`, `audio` are silently ignored.
- Error body adds `message_zh`, `source`, `upstream_code`, `request_id`; on
  429 the `code` "may be an integer" rather than a string.
  Source: https://cloud.tencent.com/document/product/1823/131595, checked 2026-12-18.

## Model discovery

`GET /v1/models` returns `id`, `object`, `name` (display name), `created`,
`status` (`online`, `pre-offline`, …). No context window, pricing or
capability fields. Models with `status: online` are usable.
Source: https://cloud.tencent.com/document/product/1823/130078, checked 2026-12-18.

## Capabilities

- Streaming: yes. Tools: yes. JSON / structured output: yes (`json_schema`).
- Reasoning: yes (model-dependent).
- Vision: multimodal understanding models exist (they have their own free
  quota per https://cloud.tencent.com/document/product/1823/130053); exact
  Hunyuan vision model names on TokenHub unconfirmed.
- Embeddings: Kinfra embedding models (endpoint unconfirmed). Rerank: unconfirmed.

## Pricing and free tier

- Official pricing: TokenHub 模型价格 https://cloud.tencent.com/document/product/1823/130055
  and 计费方式 https://cloud.tencent.com/document/product/1823/130054 (found by
  search, checked 2026-12-18; not opened, so figures unconfirmed). Language
  models bill input and output tokens separately; prices are in CNY on the
  mainland site.
- New-user free trial: each main account gets 1,000,000 tokens per language
  model and per multimodal-understanding model, valid 1 year from claim, one
  claim per model per account; campaign "runs until December 31, 2026" and
  "may continue or change". Free quota is used first; "免费额度用尽后，如果未开启
  后付费，服务将自动停止" (when the free quota runs out and pay-as-you-go is not
  enabled, the service stops). Source:
  https://cloud.tencent.com/document/product/1823/130053, checked 2026-12-18.
- A Coding Plan is a separate subscription and does not use the TokenHub free
  quota (search result, https://cloud.tencent.com/document/product/1823/130103,
  checked 2026-12-18; terms for third-party use unconfirmed).

## Rate limits and usage info

- Limits are per model (RPM, TPM, TPD, concurrency) and shown on each model's
  detail page in the console (figures unconfirmed).
- `Retry-After` header (seconds) is sent on 429 responses.
  Source: https://cloud.tencent.com/document/product/1823/131595, checked 2026-12-18.
- `X-Tokenhub-Wait-Timeout` request header (Guangzhou only) sets time to wait
  for the first byte (default 180 s, 30 s–15 min).
  Source: https://cloud.tencent.com/document/product/1823/130079, checked 2026-12-18.
- Usage / balance API with the TokenHub key: none found (unconfirmed).

Error codes (source: https://cloud.tencent.com/document/product/1823/131595, checked 2026-12-18):

| Situation | HTTP | Code |
|-----------|------|------|
| Missing / invalid / expired / disabled key | 401 | 401001–401005 |
| No free quota and pay-as-you-go off; free quota exhausted | **402** | 401007, 401008 |
| Account in arrears | **402** | 403004 |
| Permission / model access / account blocked / IP not allowed | 403 | 403001, 403002, 403003, 403005 |
| Input too long | 400 | 400003 |
| Model not found / unsupported | 400 | 400004, 400005, 400006 |
| Rate limits (rate, RPM, TPM, TPD, concurrency) | 429 | 429001–429005 |
| Upstream busy / at capacity | 429 | 429006 |
| Content filtered | 451 | 451001 |
| Server, upstream, unavailable, timeout | 500/502/503/504 | 500001, 502001, 503001, 504001 |

## Status page

No TokenHub- or Hunyuan-specific public status page found (unconfirmed).
Checked 2026-12-18.

## SDK

The docs use the OpenAI SDKs (and Anthropic-compatible clients) against the
TokenHub base URL; a TokenHub CLI is documented
(https://cloud.tencent.com/document/product/1823/138217, not opened).

## Integration notes for AmericanAI

- **Adapter:** reuse `openai_compat` with `https://tokenhub.tencentmaas.com/v1`
  (Guangzhou) or `https://tokenhub-intl.tencentmaas.com/v1` (Singapore). The
  Anthropic adapter would also work against `/v1/messages` with `x-api-key`.
- **Regional selection:** offer the two sites explicitly; keys do not cross
  and a mismatch looks like an auth error. Guangzhou schedules resources in
  mainland China; Singapore is "global" scheduling.
- **Discovery:** `/v1/models` works; filter to `status == "online"` and use
  `name` as display name (already read). No context or prices, so cost stays
  "unknown" unless entered.
- **Error parsing:** `error.code` may be a string or an integer; parse both.
- **FailureClass mapping:**
  - 401 (401001–401005) → `Auth` → `AccountUnavailable`.
  - 402 (401007, 401008, 403004) → `QuotaExhausted` → `AccountUnavailable`
    (already the default for 402).
  - 403 (403001–403005) → `Auth` → `AccountUnavailable`; 403002 (key cannot
    access this model) would be better as `ModelIncompatible`.
  - 400 400004 / 400005 / 400006 → should be `ModelNotFound` / `Unsupported` →
    `ModelIncompatible`; today they fall to `InvalidRequest` (`Fatal`).
  - 400 400003 → `ContextTooLong`; match the code, since the message wording
    was not checked.
  - 429 429001–429006 → `RateLimited` → `Transient`, honouring `Retry-After`.
  - 451 → `InvalidRequest` → `Fatal` (content filter).
  - 5xx → `Transient`.
- **Account requirements:** "腾讯云账号需要完成账号实名认证才能购买和使用云产品"
  (Tencent Cloud accounts must complete real-name verification before they
  can purchase and use cloud products). Source:
  https://cloud.tencent.com/document/product/378/3629, checked 2026-12-18.
  This is the mainland (cloud.tencent.com) account rule; requirements on the
  international site (tencentcloud.com) are unconfirmed.
