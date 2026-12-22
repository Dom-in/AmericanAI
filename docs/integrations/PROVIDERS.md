# AI providers

AmericanAI talks to model providers through `aai-gateway`. A provider is
reached with an API key (or no key, for local servers) over one of three wire
protocols. This document lists every provider kind the code knows, how an
account is added, and what the application will and will not do with vendor
subscriptions.

**Status: Built and tested against loopback servers; used by the desktop
application.** Tests: the integration tests in
[crates/aai-gateway/tests/](../../crates/aai-gateway/tests/) (`contract.rs`,
`accounts.rs`, `core.rs`) and the unit tests beside the code. **No provider
has been verified against its live service by an automated test**, and no
key was used to write this document. Internals are in
[../architecture/MODEL_GATEWAY.md](../architecture/MODEL_GATEWAY.md).

## Provider kinds

`ProviderKind::ALL` in
[crates/aai-gateway/src/catalog.rs](../../crates/aai-gateway/src/catalog.rs)
has 73 entries; their descriptors are in `catalog/cloud.rs`, `catalog/hosts.rs`,
`catalog/local.rs` and (added in 0.1.5) `catalog/more_hosts.rs` and
`catalog/more_local.rs`. Default base URLs can be overridden per account.
"Key test" is what **Test connection** does (see below).

| Kind | Default base URL (or how it is chosen) | Key | Key test | Models |
|------|------------------------------------------|-----|----------|--------|
| Anthropic | `https://api.anthropic.com` (native Messages API) | required | model list | native list |
| OpenAI | `https://api.openai.com/v1` | required | model list | list |
| Gemini | `https://generativelanguage.googleapis.com/v1beta/openai` | required | model list | list |
| xAI | `https://api.x.ai/v1` | required | model list | list |
| DeepSeek | `https://api.deepseek.com/v1` | required | `GET /user/balance` | list |
| Mistral | `https://api.mistral.ai/v1` | required | model list | list |
| Cohere | `https://api.cohere.ai/compatibility/v1` | required | native `api.cohere.com/v1/models` | native list |
| Azure AI Foundry | your resource: `https://{resource}.openai.azure.com/openai/v1` | required | `GET models` | manual (deployment names) |
| AI21 Labs | `https://api.ai21.com/studio/v1` | required | **1-token chat (billed)** | manual |
| Amazon Bedrock | `https://bedrock-runtime.{region}.amazonaws.com` (native Converse adapter) | required | model list | native list |
| IBM watsonx.ai | region list (7) | - | not available | not connectable yet |
| OpenRouter | `https://openrouter.ai/api/v1` | required | `GET key` | list |
| Together AI | `https://api.together.xyz/v1` | required | model list | list |
| Fireworks AI | `https://api.fireworks.ai/inference/v1` | required | model list | serverless list |
| Groq | `https://api.groq.com/openai/v1` | required | model list | list |
| Perplexity | `https://api.perplexity.ai/orchestrator/v1` | required | model list | list |
| Hugging Face | `https://router.huggingface.co/v1` | required | **1-token chat (billed)** | list (public) |
| NVIDIA NIM (hosted) | `https://integrate.api.nvidia.com/v1` | required | **1-token chat (billed)** | list (public) |
| Cerebras | `https://api.cerebras.ai/v1` | required | model list | list |
| DeepInfra | `https://api.deepinfra.com/v1/openai` | required | **1-token chat (billed)** | list (public) |
| Novita AI | `https://api.novita.ai/openai/v1` | required | balance (`/openapi/v1/billing/balance/detail`) | list (public; no prices) |
| SambaNova | `https://api.sambanova.ai/v1` | required | **1-token chat (billed)** | list (public) |
| Hyperbolic | `https://api.hyperbolic.ai/inference/v1` | required | model list | list |
| SiliconFlow | regions: International `api.siliconflow.com/v1`, China `api.siliconflow.cn/v1` | required | model list | chat models |
| Baidu Qianfan | `https://qianfan.baidubce.com/v2` | required | model list | list (CNY prices kept, not converted) |
| Alibaba Model Studio | regions: Singapore, Beijing (legacy DashScope hosts) | required | **1-token chat (billed)** | manual |
| Tencent Hunyuan | regions: Singapore `tokenhub-intl…/v1`, Guangzhou `tokenhub…/v1` | required | model list | list |
| Z.ai / Zhipu | regions: `api.z.ai/api/paas/v4`, `open.bigmodel.cn/api/paas/v4` | required | **1-token chat (billed)** | manual |
| Moonshot (Kimi) | regions: `api.moonshot.ai/v1`, `api.moonshot.cn/v1` | required | `GET users/me/balance` | list |
| MiniMax | regions: International, US, China | required | model list | list |
| AI/ML API | `https://api.aimlapi.com/v1` | required | `GET /v2/billing` | chat models (public list) |
| Vercel AI Gateway | `https://ai-gateway.vercel.sh/v1` | required | `GET credits` | list (public) |
| LiteLLM proxy | `http://localhost:4000/v1` (your proxy) | optional | model list | list |
| Cloudflare Workers AI | `https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1` | required | `GET …/ai/models/search` | manual |
| Baseten | `https://inference.baseten.co/v1` | required | model list | list |
| Meta Model API | `https://api.meta.ai/v1` | required | model list | list |
| Nebius Token Factory | `https://api.tokenfactory.nebius.com/v1` | required | model list | list |
| Scaleway Generative APIs | `https://api.scaleway.ai/v1` | required | **1-token chat (billed)** | manual |
| OVHcloud AI Endpoints | `https://oai.endpoints.kepler.ai.cloud.ovh.net/v1` | required | **1-token chat (billed)** | manual |
| IONOS AI Model Hub | `https://openai.inference.de-txl.ionos.com/v1` (token expires) | required | model list | `models?type=llm` |
| Upstage | `https://api.upstage.ai/v1` | required | **1-token chat (billed)** | manual |
| Reka | `https://api.reka.ai/v1` | required | model list | list (USD per token) |
| Featherless | `https://api.featherless.ai/v1` | required | **1-token chat (billed)** | list (public) |
| Chutes | `https://llm.chutes.ai/v1` | required | **1-token chat (billed)** | list (public) |
| FriendliAI | `https://api.friendli.ai/serverless/v1` | required | **1-token chat (billed)** | manual |
| Nscale | `https://inference.api.nscale.com/v1` | required | model list | list (USD per million) |
| Venice.ai | `https://api.venice.ai/api/v1` | required | `GET api_keys/rate_limits` | list (public) |
| Requesty | regions: Global `router.requesty.ai/v1`, EU `router.eu.requesty.ai/v1` | required | model list (bad key: 403) | list |
| StepFun | `https://api.stepfun.ai/v1` | required | model list | list |
| Pollinations | `https://gen.pollinations.ai/v1` | required | `GET /account/balance` | list (public) |
| Parasail | `https://api.parasail.io/v1` | required | model list | list |
| Inference.net | regions: Global `api.inference.net/v1`, US `us.api.inference.net/v1` | required | **1-token chat (billed)** | list (public, USD per token) |
| NanoGPT | `https://api.nano-gpt.com/api/v1` | required | **1-token chat (billed)** | list (public) |
| GMI Cloud | `https://api.gmi-serving.com/v1` | required | model list | list |
| Volcengine Ark / BytePlus ModelArk | regions: BytePlus `ark.ap-southeast.bytepluses.com/api/v3`, Volcengine `ark.cn-beijing.volces.com/api/v3` | required | **1-token chat (billed)** | manual |
| Ollama | `http://localhost:11434` (native API) | none | model list | native list |
| LM Studio | `http://localhost:1234/v1` | none | model list | list |
| llama.cpp | `http://localhost:8080/v1` | none | model list | list |
| LocalAI | `http://localhost:8080/v1` | none | model list | list |
| vLLM | `http://localhost:8000/v1` | none | model list | list |
| NVIDIA NIM (self-hosted) | `http://localhost:8000/v1` | none | model list | list |
| Jan | `http://127.0.0.1:1337/v1` | optional | model list | list |
| GPT4All | `http://localhost:4891/v1` (text only, no streaming) | none | model list | list |
| llamafile | `http://127.0.0.1:8080/v1` | optional | model list | list |
| KoboldCpp | `http://localhost:5001/v1` | optional | `GET /api/v1/model` | manual |
| text-generation-webui | `http://127.0.0.1:5000/v1` | optional | model list | list |
| Docker Model Runner | `http://localhost:12434/engines/v1` | none | model list | list |
| Lemonade Server | `http://localhost:13305/v1` | optional | model list | list |
| Foundry Local | `http://localhost:{port}/v1` (port changes on each start) | none | model list | `/openai/models` (array of ids) |
| Custom | none; must be supplied | optional | model list | list |
| Mock | in-process | none | model list | fixed |

Descriptor fields the UI uses: `regions` (picking one fills the base URL;
keys usually do not cross regions), `base_url_template` (for URLs with your
own resource or account id), `key_test`, `discovery`, `chat` (what the chat
endpoint accepts), `plans_not_to_use` (a warning, below) and `adapter_ready`
(watsonx is listed but cannot be added yet: it needs an IAM token exchange
and a project id).

### Addresses checked without a key

On 2026-12-18 these public endpoints were requested **without any key** to
check reachability and whether the model list needs one (401/403 = needs a
key; 200 = public):

| Endpoint | Answer | Consequence |
|---|---|---|
| `api.deepseek.com/models`, `/v1/models` | 401, 401 | `/v1` still works; default unchanged (GW-26) |
| `api.x.ai/v1/models`, `api.grok.com/v1/models` | 401, 401 | old host still works; default unchanged (GW-26) |
| `api.together.xyz/v1/models`, `api.together.ai/v1/models` | 401, 401 | old host still works; default unchanged (GW-33) |
| `api.perplexity.ai/models`, `/orchestrator/v1/models` | 404, 401 | default moved to the Orchestrator path on the same host (GW-35) |
| `api.ai21.com/studio/v1/models` | 200, empty list | manual models; key tested by chat |
| `integrate.api.nvidia.com/v1/models`, `api.sambanova.ai/v1/models`, `api.novita.ai/openai/v1/models`, `api.deepinfra.com/v1/openai/models`, `api.aimlapi.com/v1/models`, `ai-gateway.vercel.sh/v1/models` | 200 | public lists: never used as the key test |
| `api.cerebras.ai/v1/models`, `qianfan.baidubce.com/v2/models` | 403 | list needs the key |
| `api.hyperbolic.ai/inference/v1/models`, `tokenhub.tencentmaas.com/v1/models`, `inference.baseten.co/v1/models`, `api.minimax.io/v1/models`, `api.moonshot.ai/v1/models`, `api.siliconflow.com/v1/models`, `api.z.ai/api/paas/v4/models` | 401 | needs a key (Z.ai: whether a list exists with a key is unconfirmed, so models stay manual) |

Defaults were only changed where the new address is on the same server, so a
saved key is never sent to a host it was not entered for.

## Connection test

`Gateway::test_connection(account, ConnectionTestOptions)` is separate from
model discovery. Each kind's `KeyTest` says how its key is proved:

- **model list**: the list requires the key, so listing proves it;
- **named GET**: a balance, credits or key-info request with the key.
  A relative path is resolved on the account's own address; a fixed URL on
  the vendor's host (Cohere) is only used while the account is on the
  provider's default address;
- **1-token chat**: no other authenticated call proves the key, so the test
  sends one chat request with `max_tokens: 1`. **This is billed by the
  provider.** It
  runs only when the owner clicks Test and confirms (`allow_paid_chat`);
  otherwise the call is refused with `PAID_TEST_NEEDS_CONSENT` and nothing is
  sent. The request is recorded as usage like any other.

Before the owner clicks Test, the app shows what the test will send and
whether it is billed (`ConnectionTestPlan`, `TestBilling` in
`crates/aai-gateway/src/gateway/connection.rs`):

- **Billed**: the 1-token chat test; the provider bills its tokens.
- **Not billed**: local providers, which run on the owner's machine.
- **Unknown**: cloud model-list and account-info checks. They generate no
  tokens, but providers do not document them as free, so the app never calls
  them free.

`discover_models` no longer counts as a connection test where the list is
public: it only marks the account healthy when its kind's key test is the
model list. Kinds with no usable list (Z.ai, Alibaba, AI21, Azure deployments,
Cloudflare) answer discovery with "add model ids by hand", without touching
health. Tests: `a_public_model_list_does_not_prove_the_key`,
`a_billed_chat_test_needs_consent_and_is_recorded`,
`fixed_test_urls_are_not_used_on_a_custom_address`,
`kinds_without_a_model_list_say_so_without_penalty`.

## Provider profiles

Per-provider rules live in
[crates/aai-gateway/src/profiles/](../../crates/aai-gateway/src/profiles/),
one file per provider; `profiles::profile_for(kind)` dispatches to them. The
gateway uses each profile:

- `classify` before the generic rules, for every HTTP error, for errors inside
  a 200 response or a stream chunk (`error.code` is used as the status, GW-5),
  and for MiniMax-style `base_resp` errors (GW-12);
- `adjust_request` on every request body before it is sent;
- `parse_models` in discovery, falling back to the generic parser;
- `PRICE` for the generic parser's prices: a price with an Unknown unit is
  never stored, and a non-USD price (Qianfan, CNY) is kept out of the USD
  fields and recorded in the model's `details.listed_price` with its currency.

Custom, Mock and Bedrock have no profile and use the generic rules. Tests:
`the_account_profile_classifies_errors`, `discovery_uses_the_profile_price_unit`,
`every_profile_module_is_wired`.

## Plans the app must not use

Descriptors carry `plans_not_to_use`, shown as a warning when adding an
account: GLM Coding Plan (Z.ai), Qianfan Token Plan 个人版 and Coding Plan
(Baidu), MiniMax M Plan keys (terms unconfirmed), Kimi app and Kimi Code
subscriptions (Moonshot).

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
| Provider listing | The provider's model list includes prices in a documented unit (for example OpenRouter, SambaNova, Vercel, Cerebras); converted to USD per million through the provider profile's `PRICE` |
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
Generic rules (`error/generic.rs`), used when the provider's profile has
nothing specific:

- a 429 is a rate limit unless it carries an unambiguous exhaustion code
  (`insufficient_quota`, `billing_hard_limit_reached`,
  `enforced_spend_limit_reached`, "credit balance", `budget_exceeded`); the
  word "quota" alone no longer takes an account offline (GW-8/24/36);
- 410 Gone means the model was retired: another model is tried (GW-39);
- a 503 with `Retry-After` keeps the wait time (GW-19);
- more "context too long" wordings are recognised (GW-11/17);
- a refused connection to a loopback address means the local server is off:
  the account is unavailable at once, and before its next request the
  gateway checks the port with a plain TCP connect (GW-15);
- HTTP 202 "result pending" (NVIDIA hosted) is reported as unsupported (GW-32).

Anthropic: Claude 4.7 and later and Mythos reject a non-default
`temperature`/`top_p`/`top_k` with 400. The models endpoint has no capability
flag for this, so the documented rule is applied to the model id's version and
the temperature is omitted; if a model id cannot be read and the API names
the rejected parameter in a 400, the request is retried once without
sampling parameters (GW-22).

## Known gaps

- No live-provider verification.
- No native Gemini adapter; no embeddings, image or audio endpoints.
- No OAuth or cloud-identity authentication (Vertex AI, Azure Entra ID,
  AWS access-key signing for Bedrock and IBM IAM for watsonx are not
  supported). Azure works with an API key and deployment names, untested live.
- Streams that stop without their final event are failures (GW-6); a server
  that never sends one cannot be streamed from.
- No built-in prices.
- Requests have a 10-minute overall timeout and a 10-second connect timeout
  ([crates/aai-gateway/src/http.rs](../../crates/aai-gateway/src/http.rs)).
