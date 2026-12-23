# AI services added in 0.1.5

Research for the services added to the catalogue in v0.1.5
(`crates/aai-gateway/src/catalog/more_hosts.rs` and `more_local.rs`). Every fact
comes from the service's own documentation, read on **2026-12-22**. Status
codes in "List" come from one GET to the documented models URL **without a
key** (no cookies, nothing else sent). No key was used and no chat request was
made: none of these services has been checked live with a real account.

All online services take `Authorization: Bearer <key>` on an OpenAI-compatible
Chat Completions API. "Manual" means no model-list endpoint is documented, so
the owner types model ids. A list that answers without a key cannot prove a key
works; those services use another key test (a token-free GET where one is
documented, otherwise a billed 1-token chat that only runs when the owner
clicks Test).

## Online services

| Service | Base URL | List (no key) | Key test | Cost (as documented) | Source |
|---|---|---|---|---|---|
| Meta Model API | `https://api.meta.ai/v1` | `GET /v1/models` (401) | model list | Paid, pay as you go, no minimums. Standard API content is not used for training; "Contributor mode" (Muse Code subscriptions only) does train. | https://dev.meta.ai/docs/protocols/chat-completions, https://dev.meta.ai/docs/api-reference/models/list-models, https://dev.meta.ai/docs/pricing-rate-limits |
| Nebius Token Factory | `https://api.tokenfactory.nebius.com/v1` | `GET /v1/models` (401) | model list | Paid from a prepaid balance; free credits only from promo codes. "We do not use your content to train"; without Zero Data Retention content may be stored for speculative decoding. | https://docs.tokenfactory.nebius.com/, https://docs.tokenfactory.nebius.com/api-reference/models/list-models, https://docs.tokenfactory.nebius.com/legal/legal-quick-guide.md |
| Scaleway Generative APIs | `https://api.scaleway.ai/v1` | not documented: manual | 1-token chat | **Free tier with limits**: "up to 1,000,000 tokens", then billed per million tokens. "Scaleway does not use your prompts and responses for training." | https://www.scaleway.com/en/docs/generative-apis/quickstart.md, https://www.scaleway.com/en/docs/generative-apis/faq.md |
| OVHcloud AI Endpoints | `https://oai.endpoints.kepler.ai.cloud.ovh.net/v1` | not documented: manual | 1-token chat | Paid. Keys from Discovery projects (no payment method) "cannot use the service". 400 requests/min per project and model with a key. | https://docs.ovhcloud.com/en/guides/public-cloud/ai-machine-learning/ai-endpoints-virtual-models, .../ai-endpoints-getting-started, .../ai-endpoints-billing |
| IONOS AI Model Hub | `https://openai.inference.de-txl.ionos.com/v1` | `GET /v1/models?type=llm` (401) | model list | Paid per token. Tokens from the Token Manager expire after a chosen time. | https://docs.ionos.com/cloud/api-reference/ai/ai-model-hub/models/list-models.md, https://docs.ionos.com/cloud/ai/ai-model-hub/how-tos/access-management.md, https://docs.ionos.com/cloud/ai/ai-model-hub/faqs.md |
| Upstage | `https://api.upstage.ai/v1` | not documented: manual | 1-token chat | Paid (pay as you go or prepaid). API data is not used for training, except `*-contributor` models. | https://console.upstage.ai/docs/getting-started, https://console.upstage.ai/docs/resources/faq.md |
| Reka | `https://api.reka.ai/v1` | `GET /v1/models` (401); `pricing.prompt/completion` USD per token | model list | Paid, prepaid credits. | https://docs.reka.ai/chat/models.md, https://docs.reka.ai/pricing.md |
| Featherless | `https://api.featherless.ai/v1` | `GET /v1/models` (200, public); price unit not stated, not used | 1-token chat | Paid: monthly plans or prepaid credits; limits in concurrency units. | https://featherless.ai/docs/api-overview-and-common-options, https://featherless.ai/docs/api-reference-models, https://featherless.ai/docs/plans |
| Chutes | `https://llm.chutes.ai/v1` | `GET /v1/models` (200, public) | 1-token chat | Paid, prepaid credits. 402 means a billing problem. | https://chutes.ai/docs/getting-started/first-api-request/, https://chutes.ai/pricing |
| FriendliAI | `https://api.friendli.ai/serverless/v1` | not documented: manual | 1-token chat | Paid per token. | https://friendli.ai/docs/guides/serverless_endpoints/openai-compatibility, https://friendli.ai/docs/guides/model-apis/pricing.md |
| Nscale | `https://inference.api.nscale.com/v1` | `GET /v1/models` (401); `pricing.input/output` USD per million | model list | Paid per token. 429 can also mean insufficient credit. | https://docs.nscale.com/docs/use-cases/chat.md, https://docs.nscale.com/api-reference/models/list-models |
| Venice.ai | `https://api.venice.ai/api/v1` | `GET /models` (200, public); prices in `model_spec`, not used | `GET api_keys/rate_limits` | Paid per use; some models are Pro-only. The profile sends `venice_parameters.include_venice_system_prompt: false` so Venice does not add its own system prompt. | https://docs.venice.ai/api-reference/api-spec, https://docs.venice.ai/api-reference/endpoint/models/list, https://docs.venice.ai/api-reference/endpoint/chat/completions, https://docs.venice.ai/overview/pricing |
| Requesty | `https://router.requesty.ai/v1`, EU `https://router.eu.requesty.ai/v1` | `GET /v1/models` (200, public; an invalid key gets 403) | model list | Paid: provider prices plus a 5% fee on top-ups. Free models have a daily request limit (number not stated), so not labelled free. | https://docs.requesty.ai/quickstart, https://docs.requesty.ai/api-reference/endpoint/models-list, https://docs.requesty.ai/features/error-codes.md |
| StepFun | `https://api.stepfun.ai/v1` | `GET /v1/models` (401) | model list | Paid per token; identity verification needed. | https://platform.stepfun.ai/docs/en/guides/developer/openai, https://platform.stepfun.ai/docs/en/api-reference/models/list.md, https://platform.stepfun.ai/docs/en/pricing/details |
| Pollinations | `https://gen.pollinations.ai/v1` | `GET /v1/models` (200, public) | `GET https://gen.pollinations.ai/account/balance` | **Free tier with limits**: zero-price models 20 requests/min and 2,000 per rolling 24 h per account, and they "still need a positive Quest or paid balance". Other models paid. Apps are expected to use user-authorised `sk_` keys. | https://gen.pollinations.ai/docs/llm.txt |
| Parasail | `https://api.parasail.io/v1` | `GET /v1/models` (401) | model list | Paid per token; a card is needed before creating keys. | https://docs.parasail.io/parasail-docs/api-reference/chat-completions, https://docs.parasail.io/parasail-docs/billing/pricing |
| Inference.net | `https://api.inference.net/v1`, US `https://us.api.inference.net/v1` | `GET /v1/models` (200, public); `pricing.prompt/completion` USD per token | 1-token chat | Paid, $10 minimum top-up; a $0 balance returns 402. | https://inference.net/docs/api/quickstart/ |
| NanoGPT | `https://api.nano-gpt.com/api/v1` | `GET /api/v1/models` (200, public) | 1-token chat | Paid, prepaid balance. Subscription plans are "for personal, non-commercial use only" and use other addresses (flagged under "plans not to use"). | https://docs.nano-gpt.com/introduction, https://nano-gpt.com/api, https://nano-gpt.com/terms |
| GMI Cloud | `https://api.gmi-serving.com/v1` | `GET /v1/models` (401) | model list | Paid per use (free credits: unconfirmed). | https://docs.gmicloud.ai/quickstart, https://www.gmicloud.ai/en/developers |
| Volcengine Ark / BytePlus ModelArk | `https://ark.cn-beijing.volces.com/api/v3`, `https://ark.ap-southeast.bytepluses.com/api/v3` | only a signed control-plane API: manual | 1-token chat | Paid. Coding Plan uses another base URL (flagged). With an API key, `model` is the model id. | https://docs.volcengine.com/docs/82379/1330626, https://docs.byteplus.com/docs/en/modelark/base-url-and-authentication.md |

Model lists whose price unit is not documented (or that have no prices) use the
shared `profiles/price_unknown.rs`, so a price is never guessed. Reka,
Inference.net and Nscale document their units, which match the generic parser.

## Local programs

| Program | Default address | List | Notes | Source |
|---|---|---|---|---|
| llamafile | `http://127.0.0.1:8080/v1` | `GET /v1/models` | Start with `--server`; `--api-key` optional. | https://docs.mozilla.ai/llamafile/using-llamafile/api.md |
| KoboldCpp | `http://localhost:5001/v1` | `/v1/models` not documented: manual; `GET /api/v1/model` is the server check | `--password` sets an optional key. | https://github.com/LostRuins/koboldcpp/wiki |
| text-generation-webui | `http://127.0.0.1:5000/v1` | `GET /v1/models` | Start with `--api`; `--api-key` optional. | https://github.com/oobabooga/text-generation-webui/wiki/12-%E2%80%90-OpenAI-API |
| Docker Model Runner | `http://localhost:12434/engines/v1` | `GET /engines/v1/models` | Host TCP access must be on; no key. | https://docs.docker.com/ai/model-runner/api-reference/ |
| Lemonade Server | `http://localhost:13305/v1` | `GET /v1/models` (downloaded models) | `LEMONADE_API_KEY` makes a key required. | https://lemonade-server.ai/docs/api/openai/ |
| Foundry Local | `http://localhost:{port}/v1`; port changes on every start | `GET /openai/models`: a plain array of ids (`profiles/foundry_local.rs`) | `foundry server status` shows the address. Preview. | https://learn.microsoft.com/en-us/azure/foundry-local/reference/reference-rest, https://learn.microsoft.com/en-us/azure/foundry-local/reference/reference-cli |

## Checked and not added

| Service | Reason | Source |
|---|---|---|
| GitHub Models | Retired: "As of July 30, 2026, GitHub Models has been fully retired". | https://docs.github.com/en/github-models |
| Google Vertex AI | The OpenAI-compatible endpoint takes only short-lived OAuth access tokens; no documented plain API key for it. | https://docs.cloud.google.com/vertex-ai/generative-ai/docs/start/openai |
| Replicate | No OpenAI-compatible chat endpoint (predictions API only). | https://replicate.com/docs/reference/http |
| Lambda Inference API | Winding down ("As the Inference API winds down"). | https://lambda.com/inference |
| Kluster.ai | Inference service ended (end-of-life post); host no longer answers. | https://kluster.ai/blog/end-of-life-for-inference-fine-tuning-and-dedicated-deployments |
| 01.AI | Service closed (see `01ai.md`). | `01ai.md` |
| Meta Llama API (`api.llama.com`) | Docs now redirect to the Meta Model API, which is added instead. | https://dev.meta.ai/docs/ |
| Inception Labs | Platform shuts down after 2026-12-28. | https://docs.inceptionlabs.ai/support/wind-down |
| Writer | Chat is `POST /v1/chat`, not documented as OpenAI-compatible; needs its own adapter. | https://dev.writer.com/api-reference/completion-api/chat-completion |
| Poe API | Terms: no automated use "except as expressly permitted", API terms are for bot developers and forbid providing access to the APIs. | https://poe.com/tos, https://poe.com/api_terms |
| Arli AI | Base path and a text-model list are not clearly documented. | https://www.arliai.com/quick-start |
| Msty | The local port is not stated on an official page (it is editable); Msty's own Ollama service can be added as Ollama or "Your own address". | https://docs.msty.ai/studio/settings/remote-connections |
| SGLang | `/v1/models` and a default port are not documented on the OpenAI API page; use "Your own address". | https://docs.sglang.io/basic_usage/openai_api_completions.html |
