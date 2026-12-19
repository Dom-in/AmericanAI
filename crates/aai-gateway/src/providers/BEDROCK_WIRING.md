# Wiring the Bedrock adapter into the gateway

The adapter lives in `providers/bedrock/` and is exported as
`providers::{BedrockProvider, BedrockCredentials}`. It implements
`ModelProvider` (list_models, chat, chat_stream). Facts and sources:
`docs/integrations/providers/amazon-bedrock.md`.

The core still owns everything below unless a section says the adapter already does it.

## 1. ProviderKind descriptor

`ProviderKind::Bedrock` and `Protocol::Bedrock` exist in `catalog.rs`. The descriptor needs:

- `protocol: Protocol::Bedrock`, `discovery: Discovery::Native`, `requires_api_key: true`, `local: false`.
- `default_base_url: None`. Endpoints come from the region, not from a URL:
  - `bedrock-runtime.{region}.amazonaws.com` for chat;
  - `bedrock.{region}.amazonaws.com` for discovery.
- Chat features:
  - streaming, tools and images are supported, but how well depends on the model;
  - set `response_format: false`. The adapter adds the schema as a system-prompt instruction, as the Anthropic adapter does, because `outputConfig.textFormat` support per model is unconfirmed.
- Owner-facing notes:
  - short-term API keys expire within 12 hours;
  - long-term keys are "for exploration only" in AWS's words;
  - Anthropic models need the use-case form (see section 5).

## 2. Region field on the account

Bedrock needs an AWS region, for example `us-east-1`. The adapter already takes it: `BedrockProvider::new(client, region, creds)` checks it with `providers::bedrock::validate_region` and builds both endpoints from it, and the region is the SigV4 credential scope.

`validate_region` checks AWS region syntax, not a list: at least two lowercase words then a 1-3 digit number, joined by single hyphens (`us-east-1`, `us-gov-west-1`, `us-isob-east-1`, `eusc-de-east-1`). Anything with dots, slashes, colons, spaces, uppercase or a trailing suffix is refused, so a region value cannot redirect requests to another host.

Today `gateway/build.rs` reads the region back out of the base URL (`bedrock_region`). That works for API keys. The core should still:

- Add an optional `region: Option<String>` to `ProviderAccount`, `NewAccount` and `AccountPatch`, and to the accounts table through a migration, so a VPC/FIPS base URL override can carry a region too.
- Validate it on save with `validate_region` (return its message to the UI).
- In `Gateway::provider()`: use `a.region` when set, else `bedrock_region(base_url)`; with an override URL call `BedrockProvider::with_endpoints(client, region, base, base, creds)`. `with_endpoints` does not validate; the region is checked again when a SigV4 request is signed, so a bad one fails as `invalid_request` before anything is sent.
- If a region change can move a saved key, apply the same rule as "a saved key never follows the account to another server": an API key only works in the Region where it was generated, and SigV4 signatures are bound to the region.

## 3. AWS access keys (SigV4): implemented in the adapter, not wired

`BedrockCredentials::SigV4 { access_key_id, secret_access_key, session_token }` now signs every request (`bedrock/sigv4.rs`) with AWS Signature Version 4:

- service `bedrock`, the provider's region, timestamp from the system clock (`x-amz-date`);
- headers added: `x-amz-date`, `x-amz-content-sha256` (hex SHA-256 of the exact body bytes sent), `x-amz-security-token` when a session token is set, and `authorization`;
- signed headers: `host` (with port when not the default), `content-type` for POSTs, `accept` for ConverseStream, plus the three `x-amz-*` headers;
- the model id path segment is double-encoded in the canonical URI (`%3A` -> `%253A`), as AWS requires for non-S3 services;
- query pairs (ListInferenceProfiles `maxResults`/`nextToken`) are encoded and sorted for the canonical query.

Secrets: `authorization` and `x-amz-security-token` are marked sensitive (hidden from reqwest `Debug`); `BedrockCredentials`/`BedrockProvider` `Debug` print `[redacted]`; credential errors (`missing_credential`) describe the problem without the value; the secret access key is scrubbed from error text like the API key was. An empty session token counts as none. Signing never falls back to unsigned or Bearer requests.

Verified against the AWS SigV4 test-suite vectors (canonical request, string to sign, signature), the AWS docs signing-key example, and NIST / RFC 4231 vectors for the hash.

### What the core / descriptor / UI must add

1. `AuthMethod::AwsSigV4` (or equivalent) for `ProviderKind::Bedrock`, next to the existing API-key method.
2. Credential fields in the account form for that method:
   - **Access key ID** (`AKIA...` / `ASIA...`; letters and digits only; not secret, but keep it with the secret);
   - **Secret access key** (secret, password field);
   - **Session token** (optional, secret; needed for `ASIA...` temporary keys; these expire, so show that);
   - **Region** (required; validate with `validate_region`).
3. Storage: keep the three values as one JSON secret in the keyring under the account's existing secret ref, for example `{"access_key_id":"…","secret_access_key":"…","session_token":null}`. Never write them to the accounts table, logs or events.
4. In `gateway/build.rs`, `Protocol::Bedrock`: pick `BedrockCredentials::SigV4 { .. }` when the account's auth method is SigV4 (parse the JSON secret; a parse error must be a `MissingCredential` without the secret text), else `BedrockCredentials::ApiKey`.
5. Descriptor text in `catalog/cloud.rs` (Bedrock entry) still says "AWS access-key signing is not supported yet". Change it to say both API keys and IAM access keys (with optional session token) work, and that temporary credentials expire.
6. `tests/bedrock.rs::sigv4_and_empty_keys_fail_without_any_request` expects SigV4 to fail with `unsupported` and no request. That is no longer true: a SigV4 account now sends a signed request. Replace the SigV4 half with a check that the stand-in received `authorization` starting with `AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/` and an `x-amz-date` header; keep the empty-API-key half. (Not changed here: that file is outside this adapter's folder.)
7. Clock skew: AWS rejects signatures more than 15 minutes off. A `RequestExpired`/`InvalidSignatureException` error already maps to `Auth`; the UI could hint "check the computer's clock" for it.

### Crypto dependencies

`sha2 0.11.3`, `hmac 0.13.0` and `hex 0.4.3` are in `Cargo.lock` (used by other crates) but not in `crates/aai-gateway/Cargo.toml`, and that file is outside this adapter's folder. So `bedrock/sha256.rs` implements SHA-256 and HMAC-SHA256 on std alone, tested against NIST and RFC 4231 vectors. To use the crates instead, add to `crates/aai-gateway/Cargo.toml` `[dependencies]`:

```toml
sha2 = "0.11"
hmac = "0.13"
```

then replace the bodies of `sha256::sha256` and `sha256::hmac_sha256` with the crate calls (`sha2::Sha256::digest(data).into()`; `hmac::Hmac::<sha2::Sha256>::new_from_slice(key)` + `update` + `finalize().into_bytes().into()`, through `hmac::{KeyInit, Mac}`), keep `hex` as is (or add `hex = "0.4"` and use `hex::encode`), and keep the tests: they must still pass unchanged.

Rerank needs SigV4 because API keys are not allowed there. It is still out of scope for this adapter.

## 4. Connection test

`discover_models` already serves as the connection test. For Bedrock it calls `BedrockProvider::list_models`, which makes these requests:

- `GET {control}/foundation-models` (ListFoundationModels). A bad key fails here as `Auth`, so the account becomes Unavailable.
- `GET {control}/inference-profiles?maxResults=1000` (ListInferenceProfiles), at most 20 pages. A failure here is logged at debug level and ignored.

The result:

- Foundation models are listed only if they support `ON_DEMAND`. Models that need an inference profile appear under their ACTIVE profile ids instead (for example `us.anthropic...`), with the capabilities of the underlying model.
- `context_window`, `max_output_tokens` and `pricing` are always `None`, because AWS does not report them. The UI should ask the owner for overrides.
- The tools capability is `Unknown`.

## 5. Error classification

The adapter reads `x-amzn-ErrorType`, the `__type` body field, or the in-stream `:exception-type`, then maps the error:

| AWS error | ProviderError | Class |
|---|---|---|
| `ThrottlingException`, `ModelNotReadyException`, 529 | `RateLimited` (honours `Retry-After`) | Transient |
| `ServiceQuotaExceededException` | `QuotaExhausted` | AccountUnavailable |
| `AccessDeniedException`, `UnrecognizedClientException`, `InvalidClientTokenId`, `IncompleteSignature`, `NotAuthorized`, `RequestExpired`, `ExpiredTokenException` | `Auth` | AccountUnavailable |
| `FTUFormNotFilled`, or a message about "use case details" | `Auth` with a message telling the owner to submit the Anthropic use-case form in the Bedrock console | AccountUnavailable |
| `ResourceNotFoundException` | `ModelNotFound` | ModelIncompatible |
| `ValidationException` whose message mentions context or length | `ContextTooLong` | ModelIncompatible |
| `ValidationException` (anything else) | `InvalidRequest` | Fatal |
| `ModelTimeoutException` | `Timeout` | Transient |
| `InternalServerException`, `ServiceUnavailableException`, `ModelErrorException`, `modelStreamErrorException` | `Server` | Transient |
| stop reason `model_context_window_exceeded` | `ContextTooLong` | ModelIncompatible |

The use-case form error is reported as `Auth`, so its text starts with "authentication failed:". If the UI shows `kind()` to the owner, consider giving it a dedicated hint.

The API key never appears in errors:

- it is replaced with `[redacted]` in any error text;
- `Debug` output of the provider and the credentials is redacted;
- the Bearer header is marked sensitive.

## 6. Usage

`Usage.input_tokens` is Converse `inputTokens` and `output_tokens` is `outputTokens`. Bedrock also reports `cacheReadInputTokens` and `cacheWriteInputTokens`; they go to `Usage::cache_read_tokens` / `cache_write_tokens` (`Usage::from_split`).

Prompt caching: `ChatRequest::cache_breakpoints` become Converse `cachePoint` blocks (`{"cachePoint": {"type": "default"}}`) after the system text, after the last tool, and after the last block of a message, as documented in the Bedrock user guide ("Prompt caching for faster model inference"). Only models in its table get them: Claude models (system, messages, tools) and Nova Pro/Lite/Micro and Nova 2 Lite (system and messages). See `bedrock/cache.rs`.
