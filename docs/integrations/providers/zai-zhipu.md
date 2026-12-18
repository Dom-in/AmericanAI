# Z.ai / Zhipu GLM

## Summary

Zhipu's GLM models are offered on two platforms: the international Z.ai
platform (API host `api.z.ai`, docs at `docs.z.ai`) and the mainland China
BigModel platform (API host `open.bigmodel.cn`, docs at `docs.bigmodel.cn`).
Both expose an OpenAI-compatible Chat Completions API under `/api/paas/v4`.
A separate GLM Coding Plan subscription has its own endpoints and keys and is
restricted to officially supported tools.

All facts below checked 2026-12-18 unless marked "unconfirmed".

## Authentication

- `Authorization: Bearer <API key>`; keys are created at
  `https://z.ai/manage-apikey/apikey-list`. No JWT option is mentioned.
  Source: https://docs.z.ai/api-reference/introduction, checked 2026-12-18.
- BigModel uses the same scheme ("标准的 HTTP Bearer", standard HTTP Bearer).
  Source: https://docs.bigmodel.cn/cn/api/introduction, checked 2026-12-18.
- Keys for Individual (Coding) Plans, Team Plans and the standard model API
  "are now managed separately" and "are not interchangeable".
  Sources: https://docs.z.ai/devpack/quick-start.md and
  https://docs.bigmodel.cn/cn/api/introduction, checked 2026-12-18.
- Key format: not documented (unconfirmed).
- OAuth: none documented. Consumer chat subscriptions must not be used.

## Base URL and endpoints

| Platform | Standard API (OpenAI-compatible) |
|----------|----------------------------------|
| Z.ai (international) | `https://api.z.ai/api/paas/v4` |
| BigModel (mainland China) | `https://open.bigmodel.cn/api/paas/v4` |

Sources: https://docs.z.ai/api-reference/introduction and
https://docs.bigmodel.cn/cn/api/introduction, checked 2026-12-18.

- Chat (and streaming): `POST {base}/chat/completions`.
- Embeddings (BigModel): `POST https://open.bigmodel.cn/api/paas/v4/embeddings`
  (models `embedding-3`, `embedding-2`). Source:
  https://docs.bigmodel.cn/api-reference/模型-api/文本嵌入 (via search result
  snippet, checked 2026-12-18; page not opened). Z.ai international
  embeddings: not found in https://docs.z.ai/llms.txt (unconfirmed).
- Rerank (BigModel): `POST https://open.bigmodel.cn/api/paas/v4/rerank`
  (model `rerank`). Source: https://docs.bigmodel.cn/api-reference/模型-api/文本重排序
  (via search result snippet, checked 2026-12-18; page not opened). Z.ai
  international rerank: unconfirmed.
- Models list: **not documented** on either platform (see Model discovery).

GLM Coding Plan endpoints (subscription; restricted, see below):

| Platform | OpenAI Chat | Anthropic Messages |
|----------|-------------|--------------------|
| Z.ai | `https://api.z.ai/api/coding/paas/v4` | `https://api.z.ai/api/anthropic` |
| BigModel | `https://open.bigmodel.cn/api/coding/paas/v4` | `https://open.bigmodel.cn/api/anthropic` |

Sources: https://docs.z.ai/devpack/quick-start.md and
https://docs.bigmodel.cn/cn/coding-plan/quick-start, checked 2026-12-18.

## OpenAI compatibility

Partial. Z.ai advertises "OpenAI SDK Compatibility" and its quick start uses
the OpenAI Python, Node and Java SDKs pointed at `https://api.z.ai/api/paas/v4/`.
Source: https://docs.z.ai/guides/overview/quick-start, checked 2026-12-18.

Differences:

- `tool_choice` supports only `auto`.
  Source: https://docs.z.ai/guides/capabilities/function-calling.md, checked 2026-12-18.
- Thinking is controlled by a `thinking: {"type": "enabled" | "disabled"}`
  object; some models (GLM-5.4, GLM-5.3, GLM-5.3-Flash) force thinking on.
  Reasoning comes back in `reasoning_content`, which must be returned unmodified
  when preserving thinking.
  Source: https://docs.z.ai/guides/capabilities/thinking-mode.md, checked 2026-12-18.
- Errors carry numeric business codes (below), and for streaming calls that
  terminate abnormally "these codes aren't returned"; the reason appears in
  `finish_reason`. Source: https://docs.z.ai/api-reference/api-code.md, checked 2026-12-18.
- No list-models endpoint documented.

## Model discovery

No list-models endpoint is documented in the Z.ai API introduction, the Z.ai
docs index (https://docs.z.ai/llms.txt), or the BigModel API introduction.
Checked 2026-12-18. Whether `GET /api/paas/v4/models` answers is unconfirmed;
third-party libraries disagree. Models are listed on the pricing and model
pages instead.

## Capabilities

- Streaming: yes (`delta.reasoning_content` and content).
  Source: https://docs.z.ai/guides/capabilities/thinking-mode.md, checked 2026-12-18.
- Tools: yes, OpenAI-style `tools`; `tool_choice` `auto` only. Streaming tool
  calls are not covered on that page (unconfirmed).
- Vision: dedicated vision models (e.g. GLM-4.6V-Flash, GLM-5.3-Flash family).
  Source: https://docs.z.ai/guides/overview/pricing.md, checked 2026-12-18.
- JSON output: `response_format: {"type": "json_object"}`.
  Source: https://docs.z.ai/guides/capabilities/struct-output (search result
  snippet, checked 2026-12-18). `json_schema` support: unconfirmed.
- Reasoning: yes (`thinking`, `reasoning_content`).
- Embeddings and rerank: documented on BigModel (above); international unconfirmed.

## Pricing and free tier

- Official pricing (Z.ai): https://docs.z.ai/guides/overview/pricing.md, USD.
  Examples per 1M tokens (input / cached / output): GLM-5.4 $1.4 / $0.26 / $4.4;
  GLM-4.7 $0.6 / $0.11 / $2.2; GLM-4.7-FlashX $0.07 / $0.01 / $0.4. Checked 2026-12-18.
- Free models: the pricing page lists GLM-4.7-Flash, GLM-4.5-Flash and
  GLM-4.6V-Flash as "Free" for input and output. Other Flash models are paid.
  The page does not say how long these will stay free; do not present them as
  permanently free. Checked 2026-12-18.
- Free credits: none mentioned on the Z.ai pricing page. Checked 2026-12-18.
- Billing: usage bundles are consumed first, then pay-as-you-go.
  Source: https://docs.z.ai/api-reference/introduction, checked 2026-12-18.
- BigModel pricing: on the BigModel site (CNY; not fetched, unconfirmed).

## Rate limits and usage info

- Rate-limit details: `https://docs.z.ai/api-reference/rate-limit.md`
  redirects to the logged-in console page `https://z.ai/manage-apikey/rate-limits`;
  public figures and response headers are unconfirmed. Checked 2026-12-18.
- Usage / balance API: none found in the docs index (unconfirmed).

Error codes (source: https://docs.z.ai/api-reference/api-code.md, checked 2026-12-18):

| Situation | HTTP | Business code |
|-----------|------|---------------|
| Auth failed / missing / token expired / 2FA | 401 | 1000, 1001, 1003, 1005 |
| No API permission | 403 | 1220 |
| Insufficient balance or no resource package | **429** | 1113 |
| Rate limit | 429 | 1302 |
| Service overloaded | 429 | 1305 |
| Coding Plan window / weekly / monthly limit, plan expired, model not in plan | 429 | 1308, 1309, 1310, 1311, 1316–1321 |
| Fair-use restriction | 429 | 1313 |
| Unknown model | 400 | 1211 |
| Prompt too long | 400 | 1261 |
| Content filter | 400 | 1301 |
| Server / network error | 500 | 1200, 1230, 1234 |

## Status page

No official status page found. Checked 2026-12-18 (unconfirmed).

## SDK

- Z.AI Python SDK `zai-sdk` (`pip install zai-sdk`) and Java SDK
  `ai.z.openapi:zai-sdk`; the OpenAI SDKs also work.
  Source: https://docs.z.ai/guides/overview/quick-start, checked 2026-12-18.

## Integration notes for AmericanAI

- **Adapter:** reuse `openai_compat` with base URLs
  `https://api.z.ai/api/paas/v4` (international) and
  `https://open.bigmodel.cn/api/paas/v4` (mainland). Note there is no `/v1`
  suffix; the adapter appends `/chat/completions`, which matches.
- **Discovery:** `Gateway::discover_models` doubles as the connection test, so
  an undocumented `/models` route is a problem. Recommended: mark the kind
  "models entered manually" (like Perplexity) and use a cheap chat request,
  or a tolerated 404 on `/models`, as the connection test.
- **Do not offer Coding Plan endpoints as a general provider.** Z.ai states
  "The GLM Coding Plan is strictly limited to use within officially supported
  tools and products", and BigModel says the same. AmericanAI is not on those
  lists, so it should ask for a standard API key and use `/api/paas/v4`.
- **`tool_choice`:** send only `auto` (or omit) for this kind.
- **FailureClass mapping:** the HTTP status alone is not enough; parse
  `error.code` (business code).
  - 1000, 1001, 1003, 1005, 1220 → `Auth` → `AccountUnavailable`.
  - 1113 (HTTP 429) → `QuotaExhausted` → `AccountUnavailable`. The current
    `from_http` needles ("insufficient_quota", "quota", "credit", "billing")
    do **not** match "Insufficient balance or no resource package", so today
    this would be treated as a transient rate limit and retried. Add the
    needle "insufficient balance" or match the code.
  - 1302 → `RateLimited` → `Transient`.
  - 1305 → `RateLimited` / `Server` → `Transient`.
  - 1308–1321 (plan windows) → `QuotaExhausted` → `AccountUnavailable` (only
    reachable with plan keys).
  - 1211 (HTTP 400) → should be `ModelNotFound` → `ModelIncompatible`; today it
    falls to `InvalidRequest` (`Fatal`).
  - 1261 → `ContextTooLong`; message "Prompt too long" is not in the needle
    list ("prompt is too long" is), so add it or match the code.
  - 1301 → `InvalidRequest` → `Fatal`.
  - 500 codes → `Server` → `Transient`.
- **Regions and residency:** Z.ai and BigModel are separate platforms with
  separate accounts and keys. BigModel serves mainland China. Where Z.ai
  processes international requests is not stated in the pages checked
  (unconfirmed).
- **Account requirements:** BigModel: "目前调用 API 并不强制要求实名认证"
  (calling the API does not currently require real-name verification), though
  it is recommended; enterprise verification unlocks corporate bank transfer
  top-ups. Source: https://docs.bigmodel.cn/cn/faq/authentication-issues, checked 2026-12-18.
  Z.ai account requirements: not stated in the pages checked (unconfirmed).
