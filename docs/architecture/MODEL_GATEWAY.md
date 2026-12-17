# Model Gateway

Crate: `crates/aai-gateway`. Every model request in AmericanAI goes through
`Gateway`. Nothing else holds credentials or speaks a provider protocol.

## Layers

| Layer | Module | Responsibility |
|-------|--------|----------------|
| Neutral types | `types` | `ChatRequest`, `Message`, `ContentPart`, `ChatResponse`, `StreamEvent`, `ModelInfo`, `Capabilities`, `Pricing` |
| Catalogue | `catalog` | How to talk to each provider kind: protocol, default URL, whether a key is needed, local or hosted |
| Adapters | `providers` | Encode and decode one wire protocol each, behind the `ModelProvider` trait |
| Service | `gateway` | Accounts, credentials, registry sync, request execution, usage, health |

## Adding a provider

If it speaks the OpenAI Chat Completions protocol, add a `ProviderKind`
variant and a descriptor line in `catalog.rs`. Nothing else changes.

For a new protocol, implement `ModelProvider` (`list_models`, `chat`,
`chat_stream`) in `providers/`, add a `Protocol` variant, and construct it in
`Gateway::provider`. The router, agents and UI are unaffected.

## Honest metadata

- **Capabilities** are `Yes`, `No` or `Unknown`. Most model-list endpoints
  report nothing about tools or vision, so those stay `Unknown` until the
  provider reports them (OpenRouter, Ollama) or the user sets an override.
- **Pricing** is recorded only when the provider reports it (OpenRouter,
  Together) or the user enters it. Local models are priced at zero with source
  `local`. A request to a model with no price is stored with `cost_usd` NULL
  and counted under "requests with unknown cost".
- **Models** are never hardcoded. A provider with no listing endpoint
  (Perplexity) gets models through `add_manual_model`.

## Failure classification

| Class | Examples | Effect on the account |
|-------|----------|-----------------------|
| Transient | 429, 5xx, network error, timeout | Degraded. A rate limit sets a cooldown from `retry-after` or backoff. Three consecutive failures open the circuit. |
| Account unavailable | 401, 403, exhausted quota, missing key | Unavailable with a long cooldown until the user fixes it or resets health. |
| Model incompatible | unknown model, context too long, unsupported feature | None. The account is fine. |
| Fatal | malformed request | None. Switching models would not help. |

The gateway performs exactly one attempt per call. Retrying and choosing a
different account or model belong to the router.

## Streaming

`chat_stream` yields `TextDelta` events and ends with one `Completed` event
carrying the assembled response, including tool calls that arrived in
fragments. Usage is recorded when the stream completes or fails.

## Credentials

`SecretStore` has two implementations: `KeyringStore` (Windows Credential
Manager, service name `AmericanAI`) and `MemorySecretStore` for tests. An
account row stores only `secret_ref`. Removing an account deletes its secret.

## Tests

- Unit tests beside each adapter cover encoding, decoding and stream assembly.
- `tests/contract.rs` runs the gateway against loopback HTTP servers speaking
  the OpenAI and Anthropic formats: discovery, chat, streaming, cost, rate
  limits, quota, authentication recovery and secret handling.
