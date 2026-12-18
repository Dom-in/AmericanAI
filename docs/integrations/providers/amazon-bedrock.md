# Amazon Bedrock

## Summary

Amazon Bedrock is AWS's managed model service. It hosts Anthropic, Meta, Mistral, Amazon, DeepSeek, OpenAI GPT-OSS and other models, region by region.

- **Native API:** the Converse API (`bedrock-runtime`). It is one message schema for all chat models, with its own JSON shape (not OpenAI). Streaming uses `ConverseStream`.
- **OpenAI Chat Completions** is also served:
  - on `bedrock-runtime` at `/openai/v1/chat/completions`, with no models endpoint;
  - on `bedrock-mantle`, which has an OpenAI `/v1/models` but whose path prefix varies by model.
- **Auth:** either AWS SigV4 (access key and secret) or a **Bedrock API key** sent as a Bearer token.

AmericanAI's `AuthMethod` has no SigV4 today. The PROVIDERS.md "Known gaps" section lists Bedrock as unsupported.

Every fact below was checked on 2026-12-18 against the URL given next to it.

## Authentication

- **SigV4:** standard AWS request signing with an IAM principal's credentials, service name `bedrock`. Source: https://docs.aws.amazon.com/bedrock/latest/userguide/inference-chat-completions.html (curl `--aws-sigv4 "aws:amz:us-east-1:bedrock"`) (checked 2026-12-18)
- **Bedrock API keys:** `Authorization: Bearer <api-key>`, or the environment variable `AWS_BEARER_TOKEN_BEDROCK` for the SDKs. Source: https://docs.aws.amazon.com/bedrock/latest/userguide/api-keys.html (checked 2026-12-18)
  - *Short-term:* valid for up to 12 hours or the session length. Usable only in the Region where it was generated. Inherits the generating principal's permissions. AWS recommends these for production.
  - *Long-term:* lasts until a configured expiry. Backed by an IAM user (service-specific credential). AWS says these are "for exploration only".
  - Source: https://docs.aws.amazon.com/bedrock/latest/userguide/api-keys.html, https://docs.aws.amazon.com/bedrock/latest/userguide/api-keys-reference.html (checked 2026-12-18)
  - **API keys cannot call:** InvokeModelWithBidirectionalStream, Agents for Amazon Bedrock and Agents Runtime operations (this **includes Rerank**), and Data Automation. They work for the Amazon Bedrock and Bedrock Runtime APIs. Source: https://docs.aws.amazon.com/bedrock/latest/userguide/api-keys-reference.html (checked 2026-12-18)
  - Usage is controlled by the IAM actions `bedrock:CallWithBearerToken` and `bedrock-mantle:CallWithBearerToken`. Source: https://docs.aws.amazon.com/bedrock/latest/userguide/api-keys.html (checked 2026-12-18)
- Key string format: unconfirmed.
- OAuth: not applicable. Never use AWS console session cookies.

## Base URL and endpoints

Hosts follow `<service>.<region>.amazonaws.com`. For example: `bedrock.us-east-1.amazonaws.com` (control plane), `bedrock-runtime.us-east-1.amazonaws.com` and `bedrock-agent-runtime.us-east-1.amazonaws.com`. Source: https://docs.aws.amazon.com/general/latest/gr/bedrock.html (checked 2026-12-18)

| Purpose | Endpoint | Source (checked 2026-12-18) |
|---|---|---|
| Chat (native) | `POST https://bedrock-runtime.{region}.amazonaws.com/model/{modelId}/converse` | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html |
| Streaming (native) | `POST /model/{modelId}/converse-stream`. Events: `messageStart`, `contentBlockStart`, `contentBlockDelta`, `contentBlockStop`, `messageStop`, `metadata` (usage) | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_ConverseStream.html |
| Chat (OpenAI, recommended) | `POST https://bedrock-runtime.{region}.amazonaws.com/openai/v1/chat/completions` | https://docs.aws.amazon.com/bedrock/latest/userguide/inference-chat-completions.html |
| Chat (OpenAI, compatibility) | `POST https://bedrock-mantle.{region}.api.aws/v1/chat/completions` (some models use `/openai/v1`) | same |
| Models list | `GET https://bedrock.{region}.amazonaws.com/foundation-models` (ListFoundationModels). On mantle only: `GET https://bedrock-mantle.{region}.api.aws/v1/models` | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_ListFoundationModels.html, https://docs.aws.amazon.com/bedrock/latest/userguide/inference-chat-completions.html |
| Embeddings | `POST /model/{modelId}/invoke` (InvokeModel; the body format is specific to each model) | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_InvokeModel.html |
| Rerank | `POST https://bedrock-agent-runtime.{region}.amazonaws.com/rerank` (SigV4 only; API keys not allowed) | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_agent-runtime_Rerank.html |

The binary wire encoding of the ConverseStream response is not stated on the reference page, which shows a JSON union of events. AWS SDKs decode it. Unconfirmed: whether this is the AWS event-stream framing.

## OpenAI compatibility

Partial. It depends on the endpoint and the model. Source: https://docs.aws.amazon.com/bedrock/latest/userguide/inference-chat-completions.html (checked 2026-12-18)

- `bedrock-runtime` **does not implement** `GET /models`. `client.models.list()` returns 404 `UnknownOperationException`. Use ListFoundationModels and ListInferenceProfiles instead.
- On `bedrock-mantle` the path prefix differs by model (`/v1` or `/openai/v1`). A wrong prefix is rejected with "model `<id>` isn't supported on this route".
- Which models support Chat Completions on `bedrock-runtime` is listed per model card. The examples use `openai.gpt-oss-120b-1:0`. Whether, for example, Anthropic models are available over Chat Completions is unconfirmed here.
- The two endpoints have separate quotas.

## Model discovery

ListFoundationModels (`GET /foundation-models`) returns `modelSummaries[]`. Source: https://docs.aws.amazon.com/bedrock/latest/APIReference/API_ListFoundationModels.html (checked 2026-12-18)

- Fields per model: `modelId`, `modelArn`, `modelName`, `providerName`, `inputModalities`, `outputModalities` (`TEXT`, `IMAGE`, `EMBEDDING`), `responseStreamingSupported`, `inferenceTypesSupported` (`ON_DEMAND`, `PROVISIONED`), `customizationsSupported`, and `modelLifecycle.status`.
- **No context window, no pricing, no tool-support flag.**
- Filters: `byProvider`, `byOutputModality`, `byInferenceType`.
- Many models are called through **inference profile IDs** (for example `us.anthropic...`), which come from ListInferenceProfiles. Source: https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html (checked 2026-12-18)

## Capabilities

| Capability | Status | Source (checked 2026-12-18) |
|---|---|---|
| Streaming | yes (ConverseStream); per model via `responseStreamingSupported` | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_ConverseStream.html |
| Tools | yes: `toolConfig.tools` and `toolChoice`; stop reason `tool_use`; support varies by model | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html |
| Vision | per model (`inputModalities` includes `IMAGE`) | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_ListFoundationModels.html |
| JSON / structured output | `outputConfig.textFormat` (`type` plus `structure`); support per model is unconfirmed | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html |
| Reasoning | `outputConfig.effort`, plus model-specific `additionalModelRequestFields` | same |
| Embeddings | yes, through InvokeModel with Embedding-output models | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_InvokeModel.html |
| Rerank | yes (Agents Runtime `/rerank`, SigV4 only) | https://docs.aws.amazon.com/bedrock/latest/APIReference/API_agent-runtime_Rerank.html |

## Pricing and free tier

- Official pricing: https://aws.amazon.com/bedrock/pricing/ (checked 2026-12-18)
  - On-demand prices are per 1M input and output tokens, and vary by model and Region.
  - Batch inference is 50% cheaper on select models.
  - Service tiers: Flex is 50% cheaper and Priority is a 75% premium.
  - Provisioned Throughput is billed per hour.
  - The page has no Bedrock-specific free tier.
- AWS Free Tier (account-wide): new accounts get $100 in credits, and up to $200 more over 6 months. A free-plan account closes after 6 months or when credits run out unless upgraded. Bedrock is listed as "Available on both plans". Source: https://aws.amazon.com/free/ (checked 2026-12-18)
- Some models require extra steps first, for example a Marketplace agreement or the Anthropic use-case form. See the errors below.

## Rate limits and usage info

- Quotas apply **per model, per Region**. Source: https://docs.aws.amazon.com/bedrock/latest/userguide/quotas-runtime.html (checked 2026-12-18)
  - Tokens per minute: on-demand and cross-Region separately.
  - Requests per minute: only for some models.
  - Cross-Model Max Tokens Per Day: per account.
  - Quotas are viewed in the Service Quotas console. `bedrock-mantle` has separate quotas.
- Rate-limit response headers: unconfirmed; none are documented.
- Usage or balance API: none specific to Bedrock in the pages checked. AWS-wide billing APIs exist but were not verified for this report (unconfirmed).
- Error codes (Converse, ConverseStream, InvokeModel). Source: https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html, https://docs.aws.amazon.com/bedrock/latest/userguide/troubleshooting-api-error-codes.html, https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_InvokeModel.html (checked 2026-12-18)
  - Rate limit:
    - **429** `ThrottlingException` (account quota exceeded).
    - **429** `ModelNotReadyException` (the SDK retries up to 5 times).
    - **529** `overloaded_error` (transient capacity; honour `Retry-After`).
  - Quota: **400** `ServiceQuotaExceededException` ("exceeds the service quota… resubmit later", InvokeModel). There is no explicit "credit exhausted" code (unconfirmed).
  - Auth and access:
    - **403** `AccessDeniedException`, `InvalidClientTokenId`, and Marketplace agreement failed or pending.
    - **400** `IncompleteSignature`, `NotAuthorized` and `RequestExpired` (clock skew).
    - **404** `FTUFormNotFilled` (Anthropic use-case form not submitted).
  - Outage:
    - **500** `InternalServerException`.
    - **503** `ServiceUnavailableException` (capacity, not your quota).
    - **424** `ModelErrorException` (in-stream: `modelStreamErrorException`).
    - **408** `ModelTimeoutException`.
  - Other: **400** `ValidationException`, **404** `ResourceNotFoundException`.
  - Stop reason `model_context_window_exceeded` signals a context overflow.

## Status page

AWS Health Dashboard. The Bedrock troubleshooting guide says to "Check the AWS Service Health Dashboard". Source: https://docs.aws.amazon.com/bedrock/latest/userguide/troubleshooting-api-error-codes.html (checked 2026-12-18). Public URL https://health.aws.amazon.com/health/status: unconfirmed (the page body could not be read).

## SDK

- AWS SDKs: CLI v2, .NET v4, C++, Go v2, Java v2, JavaScript v3, Kotlin, PHP v3, Python (Boto3, client `bedrock-runtime`) and Ruby v3. A Rust SDK is not listed on these pages (unconfirmed). Source: https://docs.aws.amazon.com/bedrock/latest/APIReference/API_runtime_Converse.html (checked 2026-12-18)
- Short-term key generators: Python `aws-bedrock-token-generator`, JS `@aws/bedrock-token-generator`, Java `software.amazon.bedrock:aws-bedrock-token-generator`. Source: https://docs.aws.amazon.com/bedrock/latest/userguide/api-keys.html (checked 2026-12-18)

## Integration notes for AmericanAI

- **Recommended: a native `bedrock_converse` adapter** plus a region field on the account.
  - Converse has its own message, tool and usage shapes (`inputTokens`, `outputTokens`, `cacheRead/WriteInputTokens`) and a streaming encoding of its own. That is why `openai_compat` doesn't fit.
  - Discovery has to call `bedrock.{region}.amazonaws.com/foundation-models` (plus ListInferenceProfiles), not `{base}/models`.
  - Context windows and prices must come from owner overrides.
- **Quick path:** `openai_compat` pointed at `https://bedrock-runtime.{region}.amazonaws.com/openai/v1` with a **Bedrock API key** as Bearer token works for chat on models that support it. But `discover_models` (our connection test) will 404, so models must be added manually (`add_manual_model`).
- **Auth:** support Bedrock API keys first; they fit the existing `ApiKey` method.
  - Warn that short-term keys expire within 12 hours and long-term keys are "exploration only".
  - SigV4 (access key ID and secret, optional session token) would need a new `AuthMethod` variant and request signing.
  - Rerank needs SigV4.
- **FailureClass mapping (native):**
  - 429 `ThrottlingException` or `ModelNotReady`, and 529 → RateLimited → Transient.
  - 503, 500 and 424 → Server → Transient.
  - 408 → Timeout → Transient.
  - 403 `AccessDenied`, `InvalidClientTokenId`, Marketplace errors; 400 `IncompleteSignature` or `NotAuthorized`; 404 `FTUFormNotFilled` → Auth → AccountUnavailable.
  - 400 `ServiceQuotaExceededException` → RateLimited (Transient), or AccountUnavailable with a cooldown.
  - 404 `ResourceNotFound` → ModelNotFound.
  - 400 `ValidationException` → InvalidRequest, unless the message mentions context length → ContextTooLong.
  - **Gap:** `from_http` keys only on status, so a native adapter must read the AWS error type name. Exactly how it is delivered (for example a header) is unconfirmed in the pages checked.
