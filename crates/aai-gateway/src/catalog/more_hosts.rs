//! Cloud services added in 0.1.5. Every address, key header and model-list
//! path below is quoted from the service's own documentation (URL beside each
//! entry, read on 2026-12-22); research notes are in
//! docs/integrations/providers/more-services-0.1.5.md. All of them take
//! `Authorization: Bearer <key>`, the OpenAI-compatible default.
//!
//! Cost words in the notes: "Paid" unless the service's own pricing page
//! states a free allowance, which is then described with its limits.

use super::hosts::{CHAT, get, list, region};
use super::{Discovery, ProviderDescriptor, ProviderKind, Region};

pub(super) fn descriptor(k: ProviderKind) -> Option<ProviderDescriptor> {
    use ProviderDescriptor as D;
    use ProviderKind::*;
    Some(match k {
        // https://dev.meta.ai/docs/protocols/chat-completions (base URL),
        // https://dev.meta.ai/docs/api-reference/models/list-models (GET /v1/models,
        // answered 401 without a key), https://dev.meta.ai/docs/pricing-rate-limits.
        MetaModelApi => D::cloud(
            k,
            "Meta Model API",
            "https://api.meta.ai/v1",
            "Paid, pay as you go. Keys start with LLM_ and come from the Model API dashboard. Standard API content is not used to train Meta's models.",
        ),
        // https://docs.tokenfactory.nebius.com/ (base URL),
        // https://docs.tokenfactory.nebius.com/api-reference/models/list-models (401 without a key).
        Nebius => D::cloud(
            k,
            "Nebius Token Factory",
            "https://api.tokenfactory.nebius.com/v1",
            "Paid from a prepaid balance. Nebius says it does not train on your content; without Zero Data Retention it may store it for speculative decoding.",
        ),
        // https://www.scaleway.com/en/docs/generative-apis/quickstart.md (base URL, IAM
        // secret key as Bearer). No model-list endpoint is documented, so models are
        // typed in. Free allowance: https://www.scaleway.com/en/docs/generative-apis/faq.md
        Scaleway => D {
            discovery: Discovery::Manual,
            key_test: CHAT,
            ..D::cloud(
                k,
                "Scaleway Generative APIs",
                "https://api.scaleway.ai/v1",
                "Free tier with limits: up to 1,000,000 tokens, then billed per million tokens. Hosted in Paris. Uses an IAM API secret key. Type the model ids from Scaleway's model list.",
            )
        },
        // https://docs.ovhcloud.com/en/guides/public-cloud/ai-machine-learning/ai-endpoints-virtual-models
        // (base URL), .../ai-endpoints-getting-started (keys, rate limits). No
        // model-list endpoint is documented, so models are typed in.
        OvhCloud => D {
            discovery: Discovery::Manual,
            key_test: CHAT,
            ..D::cloud(
                k,
                "OVHcloud AI Endpoints",
                "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1",
                "Paid. Create the key in a Public Cloud project that has a payment method; keys from Discovery projects cannot use the service. Type the model ids from the AI Endpoints catalogue.",
            )
        },
        // https://docs.ionos.com/cloud/api-reference/ai/ai-model-hub/models/list-models.md
        // (base URL, GET /v1/models?type=llm, 401 without a token),
        // https://docs.ionos.com/cloud/ai/ai-model-hub/how-tos/access-management.md (tokens).
        Ionos => D {
            discovery: list("models?type=llm"),
            ..D::cloud(
                k,
                "IONOS AI Model Hub",
                "https://openai.inference.de-txl.ionos.com/v1",
                "Paid per token, hosted in Berlin. Uses a token from the IONOS Token Manager; tokens expire after the time you choose, so add a new one when it runs out.",
            )
        },
        // https://console.upstage.ai/docs/getting-started (base URL). No model-list
        // endpoint is documented. Training: https://console.upstage.ai/docs/resources/faq.md
        Upstage => D {
            discovery: Discovery::Manual,
            key_test: CHAT,
            ..D::cloud(
                k,
                "Upstage (Solar)",
                "https://api.upstage.ai/v1",
                "Paid, pay as you go or prepaid credits. API data is not used for training, except models whose id ends in -contributor. Type the model ids from Upstage's model list.",
            )
        },
        // https://docs.reka.ai/chat/models.md (GET /v1/models with pricing in USD per
        // token, 401 without a key), https://docs.reka.ai/pricing.md.
        Reka => D::cloud(
            k,
            "Reka",
            "https://api.reka.ai/v1",
            "Paid from prepaid credits. Its model list includes prices.",
        ),
        // https://featherless.ai/docs/api-overview-and-common-options (base URL),
        // https://featherless.ai/docs/api-reference-models (list answers without a key),
        // https://featherless.ai/docs/plans.
        Featherless => D {
            key_test: CHAT,
            ..D::cloud(
                k,
                "Featherless",
                "https://api.featherless.ai/v1",
                "Paid: a monthly plan or prepaid credits. Limits are counted in concurrent requests, and some models need a larger plan.",
            )
        },
        // https://chutes.ai/docs/getting-started/first-api-request/ (base URL, public
        // model list), https://chutes.ai/pricing.
        Chutes => D {
            key_test: CHAT,
            ..D::cloud(
                k,
                "Chutes",
                "https://llm.chutes.ai/v1",
                "Paid from prepaid credits. Create the key with invocation permission.",
            )
        },
        // https://friendli.ai/docs/guides/serverless_endpoints/openai-compatibility
        // (base URL). No model-list endpoint is documented.
        Friendli => D {
            discovery: Discovery::Manual,
            key_test: CHAT,
            ..D::cloud(
                k,
                "FriendliAI",
                "https://api.friendli.ai/serverless/v1",
                "Paid per token. Uses a personal API key. Type the model ids from Friendli's model list.",
            )
        },
        // https://docs.nscale.com/docs/use-cases/chat.md (base URL; 429 also means
        // too little credit), https://docs.nscale.com/api-reference/models/list-models
        // (pricing in USD per million tokens, 401 without a key).
        Nscale => D::cloud(
            k,
            "Nscale",
            "https://inference.api.nscale.com/v1",
            "Paid per token. A \"too many requests\" error can also mean the credit has run out.",
        ),
        // https://docs.venice.ai/api-reference/api-spec (base URL),
        // https://docs.venice.ai/api-reference/endpoint/models/list (public list),
        // GET /api_keys/rate_limits works with any key type; https://docs.venice.ai/overview/pricing.
        Venice => D {
            key_test: get("api_keys/rate_limits"),
            ..D::cloud(
                k,
                "Venice.ai",
                "https://api.venice.ai/api/v1",
                "Paid per use. Some models are for Pro accounts only.",
            )
        },
        // https://docs.requesty.ai/quickstart (base URLs),
        // https://docs.requesty.ai/api-reference/endpoint/models-list: the list answers
        // without a key, but an invalid key gets 403, so listing with the key tests it.
        Requesty => D {
            default_base_url: Some(REQUESTY[0].base_url),
            regions: REQUESTY,
            ..D::cloud(
                k,
                "Requesty",
                "https://router.requesty.ai/v1",
                "Paid router for many companies' models: their prices plus a fee on top-ups. Model ids look like company/model.",
            )
        },
        // https://platform.stepfun.ai/docs/en/guides/developer/openai (base URL),
        // https://platform.stepfun.ai/docs/en/api-reference/models/list.md (401 without a key),
        // https://platform.stepfun.ai/docs/en/pricing/details.
        StepFun => D::cloud(
            k,
            "StepFun",
            "https://api.stepfun.ai/v1",
            "Paid per token. The account needs identity verification.",
        ),
        // https://gen.pollinations.ai/docs/llm.txt: base URL, sk_ keys, public
        // GET /v1/models, GET https://gen.pollinations.ai/account/balance, and the
        // limits of zero-price models.
        Pollinations => D {
            key_test: get("../account/balance"),
            ..D::cloud(
                k,
                "Pollinations",
                "https://gen.pollinations.ai/v1",
                "Free tier with limits: zero-price models allow 20 requests a minute and 2,000 a day per account, and still need a positive balance. Other models are paid. Use a secret key that starts with sk_.",
            )
        },
        // https://docs.parasail.io/parasail-docs/api-reference/chat-completions (base URL;
        // GET /v1/models answered 401 without a key), .../billing/pricing.
        Parasail => D::cloud(
            k,
            "Parasail",
            "https://api.parasail.io/v1",
            "Paid per token; a card is needed before keys can be created. A read-only key can list models but not chat.",
        ),
        // https://inference.net/docs/api/quickstart/ (base URLs; public model list with
        // prices in USD per token; $0 balance is 402).
        InferenceNet => D {
            default_base_url: Some(INFERENCE_NET[0].base_url),
            regions: INFERENCE_NET,
            key_test: CHAT,
            ..D::cloud(
                k,
                "Inference.net",
                "https://api.inference.net/v1",
                "Paid, pay as you go with a minimum top-up. The US-only address does not serve every model.",
            )
        },
        // https://docs.nano-gpt.com/introduction and https://nano-gpt.com/api (base URL,
        // public model list), https://nano-gpt.com/terms.
        NanoGpt => D {
            key_test: CHAT,
            plans_not_to_use: Some(
                "NanoGPT subscription plans are for personal, non-commercial use and use other addresses; use a key billed from your balance.",
            ),
            ..D::cloud(
                k,
                "NanoGPT",
                "https://api.nano-gpt.com/api/v1",
                "Paid from a prepaid balance. Gives access to many companies' models.",
            )
        },
        // https://docs.gmicloud.ai/quickstart (base URL), https://www.gmicloud.ai/en/developers
        // (GET /v1/models, 401 without a key).
        GmiCloud => D::cloud(
            k,
            "GMI Cloud",
            "https://api.gmi-serving.com/v1",
            "Paid per use. Model ids look like company/model.",
        ),
        // https://docs.volcengine.com/docs/82379/1330626 (Ark base URL),
        // https://docs.byteplus.com/docs/en/modelark/base-url-and-authentication.md
        // (ModelArk base URL, Bearer API key). Models are listed only through the
        // signed control-plane API, so they are typed in.
        VolcengineArk => D {
            default_base_url: Some(VOLCENGINE[0].base_url),
            regions: VOLCENGINE,
            discovery: Discovery::Manual,
            key_test: CHAT,
            plans_not_to_use: Some(
                "Coding Plan keys use another address and may cost extra here; use a standard API key.",
            ),
            ..D::cloud(
                k,
                "Volcengine Ark / BytePlus ModelArk",
                "https://ark.ap-southeast.bytepluses.com/api/v3",
                "Paid. Volcengine (China) and BytePlus (international) are separate platforms with separate keys. Type model ids, not endpoint ids.",
            )
        },
        _ => return None,
    })
}

/// https://docs.requesty.ai/quickstart
const REQUESTY: &[Region] = &[
    region("global", "Global", "https://router.requesty.ai/v1"),
    region("eu", "EU", "https://router.eu.requesty.ai/v1"),
];

/// https://inference.net/docs/api/quickstart/
const INFERENCE_NET: &[Region] = &[
    region("global", "Global", "https://api.inference.net/v1"),
    region("us", "US only", "https://us.api.inference.net/v1"),
];

/// BytePlus ModelArk (Johor) and Volcengine Ark (Beijing), docs above.
const VOLCENGINE: &[Region] = &[
    region(
        "byteplus",
        "BytePlus ModelArk (international)",
        "https://ark.ap-southeast.bytepluses.com/api/v3",
    ),
    region(
        "cn-beijing",
        "Volcengine Ark (China)",
        "https://ark.cn-beijing.volces.com/api/v3",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Endpoint, KeyTest};

    const ADDED: [ProviderKind; 20] = {
        use ProviderKind::*;
        [
            MetaModelApi,
            Nebius,
            Scaleway,
            OvhCloud,
            Ionos,
            Upstage,
            Reka,
            Featherless,
            Chutes,
            Friendli,
            Nscale,
            Venice,
            Requesty,
            StepFun,
            Pollinations,
            Parasail,
            InferenceNet,
            NanoGpt,
            GmiCloud,
            VolcengineArk,
        ]
    };

    #[test]
    fn every_added_service_is_a_keyed_https_cloud() {
        for k in ADDED {
            let d = descriptor(k).expect("descriptor");
            assert!(d.requires_api_key && !d.local && d.adapter_ready, "{k:?}");
            let url = d.default_base_url.expect("default url");
            assert!(url.starts_with("https://"), "{k:?}: {url}");
            for r in d.regions {
                assert!(r.base_url.starts_with("https://"), "{k:?}: {r:?}");
            }
            // Cost is always stated, never "free" without limits.
            let n = d.notes.to_lowercase();
            assert!(
                n.contains("paid") || n.contains("free tier with limits"),
                "{k:?}"
            );
            assert!(!n.contains("unlimited") && !n.contains("forever"), "{k:?}");
        }
    }

    /// Lists that answer without a key cannot prove a key works.
    #[test]
    fn public_lists_and_typed_models_use_another_key_test() {
        use ProviderKind::*;
        for k in [Featherless, Chutes, InferenceNet, NanoGpt] {
            assert_eq!(k.descriptor().key_test, CHAT, "{k:?}");
        }
        assert_eq!(
            Venice.descriptor().key_test,
            KeyTest::Get {
                endpoint: Endpoint::Relative("api_keys/rate_limits")
            }
        );
        assert_eq!(
            Pollinations.descriptor().key_test,
            KeyTest::Get {
                endpoint: Endpoint::Relative("../account/balance")
            }
        );
        for k in [Scaleway, OvhCloud, Upstage, Friendli, VolcengineArk] {
            let d = k.descriptor();
            assert_eq!(d.discovery, Discovery::Manual, "{k:?}");
            assert!(d.key_test.costs_money(), "{k:?}");
        }
        for k in [MetaModelApi, Nebius, Ionos, Reka, Nscale, StepFun, Parasail] {
            assert_eq!(k.descriptor().key_test, KeyTest::ModelsList, "{k:?}");
        }
    }

    #[test]
    fn documented_addresses() {
        use ProviderKind::*;
        let url = |k: ProviderKind| k.descriptor().default_base_url.unwrap();
        assert_eq!(url(MetaModelApi), "https://api.meta.ai/v1");
        assert_eq!(url(Venice), "https://api.venice.ai/api/v1");
        assert_eq!(url(NanoGpt), "https://api.nano-gpt.com/api/v1");
        assert_eq!(url(Friendli), "https://api.friendli.ai/serverless/v1");
        assert_eq!(
            Ionos.descriptor().discovery,
            list("models?type=llm"),
            "IONOS lists chat models with type=llm"
        );
        assert_eq!(Requesty.descriptor().regions.len(), 2);
        assert_eq!(VolcengineArk.descriptor().regions.len(), 2);
        assert!(VolcengineArk.descriptor().plans_not_to_use.is_some());
    }
}
