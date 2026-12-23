//! Hosts of open-weight models, aggregators and regional vendors.
//! Facts: docs/integrations/providers/<slug>.md. Reachability notes record
//! unauthenticated GETs (no key sent) made on 2026-12-18.

use super::{Discovery, Endpoint, KeyTest, ProviderDescriptor, ProviderKind, Region};

pub(super) const CHAT: KeyTest = KeyTest::MinimalChat;

pub(super) const fn get(path: &'static str) -> KeyTest {
    KeyTest::Get {
        endpoint: Endpoint::Relative(path),
    }
}

pub(super) const fn list(path: &'static str) -> Discovery {
    Discovery::List {
        endpoint: Endpoint::Relative(path),
    }
}

pub(super) fn descriptor(k: ProviderKind) -> Option<ProviderDescriptor> {
    use ProviderDescriptor as D;
    use ProviderKind::*;
    Some(match k {
        OpenRouter => D {
            key_test: get("key"),
            ..D::cloud(
                k,
                "OpenRouter",
                "https://openrouter.ai/api/v1",
                "Aggregator for many vendors. Reports pricing and context per model.",
            )
        },
        // GW-33: docs use https://api.together.ai/v1; api.together.xyz still
        // answered 401 without a key, so saved keys stay on it.
        Together => D::cloud(
            k,
            "Together AI",
            "https://api.together.xyz/v1",
            "Hosts open-weight models. Inference needs a first purchase; a zero balance returns 402.",
        ),
        Fireworks => D {
            discovery: Discovery::List {
                endpoint: Endpoint::Absolute(crate::profiles::fireworks_ai::SERVERLESS_MODELS_URL),
            },
            ..D::cloud(
                k,
                "Fireworks AI",
                "https://api.fireworks.ai/inference/v1",
                "Hosts open-weight models.",
            )
        },
        Groq => D::cloud(
            k,
            "Groq",
            "https://api.groq.com/openai/v1",
            "Low-latency inference for open-weight models.",
        ),
        // GW-35: Sonar /chat/completions support ended 2026-09-27; the
        // Orchestrator API is on the same host, so saved keys stay on it.
        // GET /orchestrator/v1/models answered 401 without a key (2026-12-18).
        Perplexity => D::cloud(
            k,
            "Perplexity",
            "https://api.perplexity.ai/orchestrator/v1",
            "Perplexity Orchestrator API. A Pro or Max subscription does not include API credits.",
        ),
        HuggingFace => D {
            // GW-2: the router's model list answers without a token.
            key_test: CHAT,
            ..D::cloud(
                k,
                "Hugging Face",
                "https://router.huggingface.co/v1",
                "Inference Providers router, using a fine-grained token with \"Make calls to Inference Providers\".",
            )
        },
        NvidiaNim => D {
            // GET /v1/models answered 200 without a key (2026-12-18).
            key_test: CHAT,
            ..D::cloud(
                k,
                "NVIDIA NIM (hosted)",
                "https://integrate.api.nvidia.com/v1",
                "Trial access for prototyping; production use needs an NVIDIA AI Enterprise licence. Model ids can change without notice. Responses that arrive as \"result pending\" (HTTP 202) are not supported.",
            )
        },
        Cerebras => D::cloud(
            k,
            "Cerebras",
            "https://api.cerebras.ai/v1",
            "Paid service. A one-time trial credit is given after adding a payment method; it is not a free tier.",
        ),
        DeepInfra => D {
            // The model list is anonymous without the models:read scope.
            key_test: CHAT,
            ..D::cloud(
                k,
                "DeepInfra",
                "https://api.deepinfra.com/v1/openai",
                "Pay-as-you-go host of open-weight models.",
            )
        },
        Novita => D {
            key_test: get("../../openapi/v1/billing/balance/detail"),
            ..D::cloud(
                k,
                "Novita AI",
                "https://api.novita.ai/openai/v1",
                "Prepaid per-token host. Prices in its model list are not used: their unit is not documented.",
            )
        },
        SambaNova => D {
            // GET /v1/models answered 200 without a key (2026-12-18).
            key_test: CHAT,
            ..D::cloud(
                k,
                "SambaNova Cloud",
                "https://api.sambanova.ai/v1",
                "Models are marked preview and for evaluation. Without a payment method the account has low daily limits.",
            )
        },
        Hyperbolic => D::cloud(
            k,
            "Hyperbolic",
            "https://api.hyperbolic.ai/inference/v1",
            "Needs an sk_live_ key and a balance of at least $5. No free tier.",
        ),
        SiliconFlow => D {
            default_base_url: Some(SILICONFLOW[0].base_url),
            regions: SILICONFLOW,
            discovery: list("models?sub_type=chat"),
            ..D::cloud(
                k,
                "SiliconFlow",
                "https://api.siliconflow.com/v1",
                "International and China are separate platforms with separate keys. On China, free models need real-name verification.",
            )
        },
        BaiduQianfan => D {
            plans_not_to_use: Some(
                "Qianfan Token Plan 个人版 and the Coding Plan are limited to interactive coding tools; use a standard Qianfan API key.",
            ),
            ..D::cloud(
                k,
                "Baidu Qianfan",
                "https://qianfan.baidubce.com/v2",
                "Mainland China host. Prices are in CNY and are not converted. \"Model not found\" arrives as HTTP 401.",
            )
        },
        AlibabaModelStudio => D {
            default_base_url: Some(ALIBABA[0].base_url),
            regions: ALIBABA,
            discovery: Discovery::Manual,
            key_test: CHAT,
            ..D::cloud(
                k,
                "Alibaba Cloud Model Studio",
                "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
                "Keys are bound to a region. The free quota for new users applies in Singapore only; usage is billed after it unless \"Free Quota Only\" is on.",
            )
        },
        TencentHunyuan => D {
            default_base_url: Some(TENCENT[0].base_url),
            regions: TENCENT,
            ..D::cloud(
                k,
                "Tencent Hunyuan (TokenHub)",
                "https://tokenhub-intl.tencentmaas.com/v1",
                "Keys do not work across sites. Mainland accounts need real-name verification.",
            )
        },
        Zai => D {
            default_base_url: Some(ZAI[0].base_url),
            regions: ZAI,
            discovery: Discovery::Manual,
            key_test: CHAT,
            plans_not_to_use: Some(
                "GLM Coding Plan keys and its /api/coding/paas/v4 endpoints are limited to officially supported tools; use a standard API key.",
            ),
            ..D::cloud(
                k,
                "Z.ai / Zhipu GLM",
                "https://api.z.ai/api/paas/v4",
                "International (Z.ai) and mainland (BigModel) are separate platforms with separate keys.",
            )
        },
        Moonshot => D {
            default_base_url: Some(MOONSHOT[0].base_url),
            regions: MOONSHOT,
            key_test: get("users/me/balance"),
            plans_not_to_use: Some(
                "The Kimi app and Kimi Code subscriptions are separate products; use a platform API key.",
            ),
            ..D::cloud(
                k,
                "Moonshot AI (Kimi)",
                "https://api.moonshot.ai/v1",
                "International and China keys are independent; a key from the other site returns 401.",
            )
        },
        MiniMax => D {
            default_base_url: Some(MINIMAX[0].base_url),
            regions: MINIMAX,
            plans_not_to_use: Some(
                "M Plan subscription keys: whether third-party apps may use them is not stated, so use a pay-as-you-go key.",
            ),
            ..D::cloud(
                k,
                "MiniMax",
                "https://api.minimax.io/v1",
                "Errors can arrive inside HTTP 200 responses (base_resp); the gateway checks every response.",
            )
        },
        AimlApi => D {
            // The model list needs no key (GW-40); /v2/billing does.
            key_test: get("../v2/billing"),
            discovery: list(
                "models?type=openai/chat-completions&include=pricing,capabilities,modalities",
            ),
            ..D::cloud(
                k,
                "AI/ML API",
                "https://api.aimlapi.com/v1",
                "Paid aggregator; its free tier is paused. Running out of credit is HTTP 403.",
            )
        },
        VercelAiGateway => D {
            key_test: get("credits"),
            ..D::cloud(
                k,
                "Vercel AI Gateway",
                "https://ai-gateway.vercel.sh/v1",
                "Model ids look like creator/model. A monthly included credit covers some models only, and stops once credits are bought.",
            )
        },
        LiteLlm => D {
            requires_api_key: false,
            ..D::cloud(
                k,
                "LiteLLM proxy",
                "http://localhost:4000/v1",
                "Your own LiteLLM proxy. Use a virtual key, not the master key. Upstream providers still charge for every call.",
            )
        },
        CloudflareWorkersAi => D {
            default_base_url: None,
            base_url_template: Some(
                "https://api.cloudflare.com/client/v4/accounts/{account_id}/ai/v1",
            ),
            discovery: Discovery::Manual,
            key_test: get("../models/search?per_page=1"),
            ..D::cloud(
                k,
                "Cloudflare Workers AI",
                "https://example.invalid",
                "Needs your account id in the URL and an API token with Workers AI Read and Edit. Every account has a daily Neuron allocation; past it, requests fail on the Free plan and are billed on the Paid plan.",
            )
        },
        Baseten => D::cloud(
            k,
            "Baseten Model APIs",
            "https://inference.baseten.co/v1",
            "Paid. A stream can stop without an end marker; the gateway counts that as a failure.",
        ),
        _ => return None,
    })
}

pub(super) const fn region(
    id: &'static str,
    label: &'static str,
    base_url: &'static str,
) -> Region {
    Region {
        id,
        label,
        base_url,
    }
}

/// siliconflow.md (docs.siliconflow.com / docs.siliconflow.cn).
const SILICONFLOW: &[Region] = &[
    region("com", "International", "https://api.siliconflow.com/v1"),
    region("cn", "China (mainland)", "https://api.siliconflow.cn/v1"),
];

/// alibaba-model-studio.md: legacy hosts "still work as usual"; the newer
/// workspace hosts need the owner's workspace id, so they are entered by hand.
const ALIBABA: &[Region] = &[
    region(
        "ap-southeast-1",
        "Singapore",
        "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
    ),
    region(
        "cn-beijing",
        "China (Beijing)",
        "https://dashscope.aliyuncs.com/compatible-mode/v1",
    ),
];

/// tencent-hunyuan.md (cloud.tencent.com/document/product/1823/130078).
const TENCENT: &[Region] = &[
    region(
        "intl",
        "Singapore (global)",
        "https://tokenhub-intl.tencentmaas.com/v1",
    ),
    region(
        "cn",
        "Guangzhou (mainland China)",
        "https://tokenhub.tencentmaas.com/v1",
    ),
];

/// zai-zhipu.md (docs.z.ai, docs.bigmodel.cn).
const ZAI: &[Region] = &[
    region(
        "intl",
        "International (Z.ai)",
        "https://api.z.ai/api/paas/v4",
    ),
    region(
        "cn",
        "China (BigModel)",
        "https://open.bigmodel.cn/api/paas/v4",
    ),
];

/// moonshot-kimi.md (platform.kimi.ai, platform.kimi.com).
const MOONSHOT: &[Region] = &[
    region("intl", "International", "https://api.moonshot.ai/v1"),
    region("cn", "China (mainland)", "https://api.moonshot.cn/v1"),
];

/// minimax.md (platform.minimax.io quickstart and the .cn equivalent).
const MINIMAX: &[Region] = &[
    region("intl", "International", "https://api.minimax.io/v1"),
    region(
        "us",
        "US hosting (pay-as-you-go keys, selected models)",
        "https://api-us.minimax.io/v1",
    ),
    region("cn", "China (mainland)", "https://api.minimax.cn/v1"),
];
