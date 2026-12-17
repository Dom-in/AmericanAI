# AI providers

AmericanAI talks to model providers through `aai-gateway`. A provider is
reached with an API key (or no key, for local servers) over one of three wire
protocols. This document lists every provider kind the code knows, how an
account is added, and what the application will and will not do with vendor
subscriptions.

**Status: Built and tested against loopback servers; used by the desktop
application.** Tests:
[crates/aai-gateway/tests/contract.rs](../../crates/aai-gateway/tests/contract.rs)
(12). **No provider has been verified against its live service by an
automated test**, and the author of this document did not exercise any live
provider. Internals are in
[../architecture/MODEL_GATEWAY.md](../architecture/MODEL_GATEWAY.md).

## Provider kinds

`ProviderKind::ALL` in
[crates/aai-gateway/src/catalog.rs](../../crates/aai-gateway/src/catalog.rs)
has 20 entries. Default base URLs are those in the code and can be overridden
per account.

| Kind | Protocol | Default base URL | Key | Runs locally |
|------|----------|------------------|-----|--------------|
| Anthropic | Anthropic Messages | `https://api.anthropic.com` | required | no |
| OpenAI | OpenAI chat completions | `https://api.openai.com/v1` | required | no |
| Gemini | OpenAI-compatible | `https://generativelanguage.googleapis.com/v1beta/openai` | required | no |
| xAI | OpenAI-compatible | `https://api.x.ai/v1` | required | no |
| DeepSeek | OpenAI-compatible | `https://api.deepseek.com/v1` | required | no |
| Mistral | OpenAI-compatible | `https://api.mistral.ai/v1` | required | no |
| OpenRouter | OpenAI-compatible | `https://openrouter.ai/api/v1` | required | no |
| Together | OpenAI-compatible | `https://api.together.xyz/v1` | required | no |
| Fireworks | OpenAI-compatible | `https://api.fireworks.ai/inference/v1` | required | no |
| Groq | OpenAI-compatible | `https://api.groq.com/openai/v1` | required | no |
| Perplexity | OpenAI-compatible | `https://api.perplexity.ai` | required | no (models are entered manually) |
| Cohere | OpenAI-compatible | `https://api.cohere.ai/compatibility/v1` | required | no |
| Hugging Face | OpenAI-compatible | `https://router.huggingface.co/v1` | required | no |
| Ollama | Ollama native | `http://localhost:11434` | none | yes |
| LM Studio | OpenAI-compatible | `http://localhost:1234/v1` | none | yes |
| llama.cpp | OpenAI-compatible | `http://localhost:8080/v1` | none | yes |
| LocalAI | OpenAI-compatible | `http://localhost:8080/v1` | none | yes |
| vLLM | OpenAI-compatible | `http://localhost:8000/v1` | none | yes |
| Custom | OpenAI-compatible | none; must be supplied | optional | no |
| Mock | In-process | n/a | none | yes |

Only three adapters exist
([crates/aai-gateway/src/providers/](../../crates/aai-gateway/src/providers/)):
Anthropic Messages, OpenAI-compatible chat completions, and Ollama. Seventeen
kinds share the OpenAI-compatible adapter. How faithfully each vendor's
compatibility endpoint matches it (tool calls, streaming usage, error bodies)
is not tested per vendor. The Gemini and Cohere entries in particular use
those vendors' compatibility endpoints, not their native APIs.

Mock is a scripted provider for tests and for trying the application offline.
Its models (`mock-fast`, `mock-smart`) return canned text, not model output.

## Adding an account

In the desktop: AI Accounts, Add account; see
[../user-guide/CONNECTING_AI_ACCOUNTS.md](../user-guide/CONNECTING_AI_ACCOUNTS.md).
In code: `Gateway::add_account(NewAccount)`.

1. The account row is stored in `provider_accounts`. The key goes to the OS
   credential store (`KeyringStore`, service `AmericanAI`, entry
   `account:<id>`); the row keeps only `has_secret`.
2. `Gateway::discover_models(account_id)` asks the provider for its model
   list. This is also the connection test: it fails with a classified error if
   the key or address is wrong.
3. Models that the provider does not list can be added with
   `add_manual_model`; capabilities and prices can be corrected with
   `set_model_overrides`. Overrides survive rediscovery
   (`rediscovery_marks_vanished_models_unavailable_and_keeps_overrides`).

Several accounts for the same provider are allowed. `AuthMethod` has exactly
two values: `ApiKey` and `None`.

## API keys versus consumer subscriptions

This is the most common misunderstanding, so plainly:

- **A consumer subscription does not include API access.** Claude Pro or Max,
  ChatGPT Plus or Pro, Gemini Advanced and similar plans pay for the vendor's
  own applications. API usage is a separate product, billed separately, with
  its own key from the vendor's developer console. A subscription login
  cannot be entered into AmericanAI.
- **AmericanAI does not use session cookies and does not impersonate a
  vendor's client.** It does not log into a vendor website, reuse a browser
  session, copy tokens from another application, or present itself as an
  official client to obtain subscription-priced access. There is no code for
  any of that, and `AuthMethod` has no variant that could hold it. Doing so
  would breach the providers' terms and put the user's account at risk.
- The catalogue's notes for Anthropic and OpenAI carry this warning, and the
  desktop shows it when adding those accounts.
- If a vendor publishes an officially supported way for third-party
  applications to use a subscription, it would be added as a new
  `AuthMethod`. None is implemented.

Consequence for "what happens when I hit my limit": the limits AmericanAI
encounters are API limits (rate limits, spend limits, exhausted credit), not
the rolling usage windows of consumer plans.

## Local models

Ollama uses its native API (`/api/tags` to list, `/api/show` for details).
LM Studio, llama.cpp, LocalAI and vLLM use their OpenAI-compatible servers.
The desktop's Local AI screen probes the default ports
(`AppCore::probe_all_local`) and offers to add what answers. AmericanAI does
not start, stop, download or manage local model servers; they must already be
running. Capability flags for local models (tool calling, vision) are only as
good as what the server reports and may be wrong or missing; correct them
with overrides.

## Cost, and what "cost unknown" means

The gateway records one `model_usage` row per request with token counts. A
cost in USD is computed **only when a price for that model is known**:

| Price source | When |
|--------------|------|
| Provider listing | The provider's model list includes prices (OpenRouter and Together do) |
| Local | Local and mock models are priced at zero |
| Owner override | A price entered with `set_model_overrides` |
| None | Every other case, including Anthropic and OpenAI direct accounts unless the owner enters prices |

AmericanAI ships no built-in price table. When no price is known the request's
cost is stored as empty, **not as zero**. Totals in Analytics add up only
known costs and show separately how many successful requests had unknown cost
(`requests_with_unknown_cost`). A total of $0.00 next to a non-zero unknown
count means "not measured", not "free". Two further consequences:

- An account's monthly limit counts known costs only.
- Token counts are the provider's own figures; when a provider omits usage
  from a response they are recorded as absent.

Test: `openai_compatible_discovery_chat_and_cost`.

## Errors and account health

Provider failures are classified and change the account's health and
cooldown; see [../architecture/FAILOVER.md](../architecture/FAILOVER.md).

## Known gaps

- No live-provider verification.
- No native Gemini or Cohere adapter; no embeddings, image or audio endpoints.
- No OAuth or cloud-identity authentication (Bedrock, Vertex AI and Azure
  OpenAI's identity-based access are not supported; Azure with an API key
  might work through Custom, untested).
- No built-in prices.
- Requests have a 10-minute overall timeout and a 10-second connect timeout
  ([crates/aai-gateway/src/http.rs](../../crates/aai-gateway/src/http.rs)).
