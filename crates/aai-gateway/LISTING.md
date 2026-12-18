# Listing a connected account's models

For the model catalogue (`aai-models`) and the desktop app.

```rust
let models: Vec<aai_gateway::ModelInfo> = gateway.list_models(account_id).await?;
```

- **Read-only.** It asks the provider and returns its answer. The registry is
  not changed; call `Gateway::discover_models` to store the list.
- **Only what the provider reports.** No model is added from a built-in list.
  An empty answer is an empty `Vec`.
- **Unknown stays unknown.** A capability the provider does not state is
  `Support::Unknown`. A price it does not state, or states in an unknown unit
  or a currency other than USD, is `pricing: None` (a known non-USD price is
  kept in `details.listed_price`, never converted). Local providers report
  a zero price with `source: InfoSource::Local`. `context_window` and
  `max_output_tokens` are `None` when not reported.
  Exceptions that follow from the wire protocol and not from a guess:
  `streaming` is `Yes` for OpenAI-compatible and Anthropic models, and
  `tools` is `Yes` for Anthropic models (part of the Messages API).
- **Errors** come back as `GatewayError::Provider(ProviderError)` with the
  usual classes; use `ProviderError::class()` (`Transient`,
  `AccountUnavailable`, `ModelIncompatible`, `Fatal`) and `kind()` for the
  stored identifier. A provider with no usable list (`Discovery::Manual`)
  returns `ProviderError::Unsupported`: offer manual model ids instead. An
  unknown account is `GatewayError::AccountNotFound`.
- **Health.** A failure counts against the account's health like any
  request. A success marks the account healthy only when the provider's list
  needs the key (`KeyTest::ModelsList`); some lists are public.

## Connection test

`Gateway::connection_test_plan(account)` says, without sending anything,
what `Gateway::test_connection` will send and whether it is billed:

- `billing: Billed`: a 1-token chat request (`sends_chat_request: true`);
  it only runs with `ConnectionTestOptions { allow_paid_chat: true, .. }`.
- `billing: NotBilled`: a local provider on the user's machine.
- `billing: Unknown`: a cloud call that generates no tokens (model list or
  account-info read). Providers do not document these as free, so the app
  must not call them free.

`ConnectionTestReport` repeats `billing`, `billing_note` and
`sent_chat_request` for the test that ran.

Tests: `tests/listing.rs` (loopback stand-in servers).
