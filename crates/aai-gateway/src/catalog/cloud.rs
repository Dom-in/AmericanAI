//! Major model vendors. Facts: docs/integrations/providers/<slug>.md.

use super::{Discovery, Endpoint, KeyTest, Protocol, ProviderDescriptor, ProviderKind, Region};

pub(super) fn descriptor(k: ProviderKind) -> Option<ProviderDescriptor> {
    use ProviderDescriptor as D;
    use ProviderKind::*;
    Some(match k {
        Anthropic => D {
            protocol: Protocol::AnthropicMessages,
            discovery: Discovery::Native,
            ..D::cloud(
                k,
                "Anthropic",
                "https://api.anthropic.com",
                "Claude API. A Claude.ai consumer subscription does not include API access; use a Console API key.",
            )
        },
        OpenAi => D::cloud(
            k,
            "OpenAI",
            "https://api.openai.com/v1",
            "OpenAI Platform API key. A ChatGPT subscription does not include API access.",
        ),
        // Connected only by "Continue with ChatGPT", never by a typed key or
        // address, so it is not offered in the dialog that asks for those.
        ChatGptPlan => D {
            protocol: Protocol::ChatGptPlan,
            requires_api_key: false,
            discovery: Discovery::Native,
            adapter_ready: false,
            ..D::cloud(
                k,
                "ChatGPT plan",
                "https://api.openai.com/v1",
                "Uses your own ChatGPT plan. Connect it with Continue with ChatGPT; there is no API key to enter.",
            )
        },
        Gemini => D::cloud(
            k,
            "Google Gemini",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "Gemini API key from Google AI Studio, via Google's OpenAI-compatible endpoint.",
        ),
        // GW-26: docs now also show https://api.grok.com. Both answered an
        // unauthenticated GET /v1/models with 401 on 2026-12-18, so the
        // existing address still works and saved keys are not moved.
        Xai => D::cloud(k, "xAI (Grok)", "https://api.x.ai/v1", "xAI API key."),
        // GW-26: docs show https://api.deepseek.com; /v1/models and /models both
        // answered 401 without a key on 2026-12-18, so /v1 still works.
        DeepSeek => D {
            key_test: KeyTest::Get {
                endpoint: Endpoint::Relative("../user/balance"),
            },
            ..D::cloud(
                k,
                "DeepSeek",
                "https://api.deepseek.com/v1",
                "DeepSeek platform API key.",
            )
        },
        Mistral => D::cloud(
            k,
            "Mistral",
            "https://api.mistral.ai/v1",
            "Mistral La Plateforme API key. A free-mode key can pass the test and still be refused for chat (402 code 2314) until pay-as-you-go is enabled.",
        ),
        Cohere => D {
            // GW-27: the compatibility API has no models list; the native one does.
            key_test: KeyTest::Get {
                endpoint: Endpoint::Absolute(
                    "https://api.cohere.com/v1/models?endpoint=chat&page_size=1000",
                ),
            },
            discovery: Discovery::List {
                endpoint: Endpoint::Absolute(
                    "https://api.cohere.com/v1/models?endpoint=chat&page_size=1000",
                ),
            },
            ..D::cloud(
                k,
                "Cohere",
                "https://api.cohere.ai/compatibility/v1",
                "Via Cohere's OpenAI compatibility API. Trial keys are limited to 1,000 calls a month and not for commercial use.",
            )
        },
        AzureFoundry => D {
            default_base_url: None,
            base_url_template: Some("https://{resource}.openai.azure.com/openai/v1"),
            // GW-28: `model` is the owner's deployment name.
            discovery: Discovery::Manual,
            key_test: KeyTest::Get {
                endpoint: Endpoint::Relative("models"),
            },
            ..D::cloud(
                k,
                "Azure AI Foundry / Azure OpenAI",
                "https://example.invalid",
                "Enter your resource's endpoint (…openai.azure.com/openai/v1 or …services.ai.azure.com/openai/v1) and add each deployment name as a model. Entra ID sign-in is not supported.",
            )
        },
        Ai21 => D {
            // A public GET /studio/v1/models answered 200 with an empty list on
            // 2026-12-18: it neither lists models nor proves the key.
            discovery: Discovery::Manual,
            key_test: KeyTest::MinimalChat,
            ..D::cloud(
                k,
                "AI21 Labs",
                "https://api.ai21.com/studio/v1",
                "Jamba models; add model ids (e.g. jamba-large, jamba-mini) by hand. Streaming cannot be combined with tools.",
            )
        },
        Bedrock => D {
            protocol: Protocol::Bedrock,
            default_base_url: None,
            base_url_template: Some("https://bedrock-runtime.{region}.amazonaws.com"),
            discovery: Discovery::Native,
            key_test: KeyTest::ModelsList,
            ..D::cloud(
                k,
                "Amazon Bedrock",
                "https://example.invalid",
                "Bedrock API key (Bearer) or IAM access key ID and secret access key (with an optional session token), signed with AWS SigV4. Short-term API keys last up to 12 hours and work only in their region; temporary IAM credentials (session tokens) also expire.",
            )
        },
        Watsonx => D {
            protocol: Protocol::Watsonx,
            default_base_url: None,
            regions: WATSONX,
            discovery: Discovery::Manual,
            key_test: KeyTest::NotAvailable,
            adapter_ready: false,
            ..D::cloud(
                k,
                "IBM watsonx.ai",
                "https://example.invalid",
                "Not connectable yet: watsonx needs an IAM token exchange and a project id on every request. The Lite plan is free with limited capacity; other plans are paid.",
            )
        },
        _ => return None,
    })
}

/// Source: docs/integrations/providers/ibm-watsonx-ai.md (https://cloud.ibm.com/apidocs/watsonx-ai).
const WATSONX: &[Region] = &[
    Region {
        id: "us-south",
        label: "Dallas",
        base_url: "https://us-south.ml.cloud.ibm.com/ml/v1",
    },
    Region {
        id: "eu-de",
        label: "Frankfurt",
        base_url: "https://eu-de.ml.cloud.ibm.com/ml/v1",
    },
    Region {
        id: "eu-gb",
        label: "London",
        base_url: "https://eu-gb.ml.cloud.ibm.com/ml/v1",
    },
    Region {
        id: "jp-tok",
        label: "Tokyo",
        base_url: "https://jp-tok.ml.cloud.ibm.com/ml/v1",
    },
    Region {
        id: "au-syd",
        label: "Sydney",
        base_url: "https://au-syd.ml.cloud.ibm.com/ml/v1",
    },
    Region {
        id: "ca-tor",
        label: "Toronto",
        base_url: "https://ca-tor.ml.cloud.ibm.com/ml/v1",
    },
    Region {
        id: "ap-south-1",
        label: "Mumbai",
        base_url: "https://ap-south-1.aws.wxai.ibm.com/ml/v1",
    },
];
