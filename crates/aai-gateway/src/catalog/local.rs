//! Servers on the owner's machine, plus Custom, Mock and a paired computer.
//! Facts: docs/integrations/providers/<slug>.md and LOCAL_DETECTION.md.

use super::{ChatFeatures, Discovery, KeyTest, Protocol, ProviderDescriptor, ProviderKind};

pub(super) fn descriptor(k: ProviderKind) -> Option<ProviderDescriptor> {
    use ProviderDescriptor as D;
    use ProviderKind::*;
    Some(match k {
        Ollama => D {
            protocol: Protocol::Ollama,
            discovery: Discovery::Native,
            ..D::local(
                k,
                "Ollama",
                "http://localhost:11434",
                "Local models served by Ollama.",
            )
        },
        LmStudio => D::local(
            k,
            "LM Studio",
            "http://localhost:1234/v1",
            "LM Studio local server (enable it in the Developer tab).",
        ),
        LlamaCpp => D::local(
            k,
            "llama.cpp",
            "http://localhost:8080/v1",
            "llama-server from llama.cpp.",
        ),
        LocalAi => D::local(k, "LocalAI", "http://localhost:8080/v1", "LocalAI server."),
        Vllm => D::local(
            k,
            "vLLM",
            "http://localhost:8000/v1",
            "vLLM OpenAI-compatible server (self-hosted).",
        ),
        NvidiaNimSelfHosted => D::local(
            k,
            "NVIDIA NIM (self-hosted)",
            "http://localhost:8000/v1",
            "A NIM container on your own GPU. Shares port 8000 with vLLM. Production use needs an NVIDIA AI Enterprise licence.",
        ),
        Jan => D::local(
            k,
            "Jan",
            "http://127.0.0.1:1337/v1",
            "Jan's local API server (Settings > Local API Server). If you set an API key in Jan, enter it here.",
        ),
        Gpt4All => D {
            // gpt4all.md: streaming, tools, response_format and images all return 400.
            chat: ChatFeatures {
                streaming: false,
                tools: false,
                images: false,
                response_format: false,
            },
            ..D::local(
                k,
                "GPT4All",
                "http://localhost:4891/v1",
                "GPT4All's local API server (Settings > Application > Advanced). Text only, no streaming or tools. The project looks inactive.",
            )
        },
        Custom => D {
            default_base_url: None,
            requires_api_key: false,
            local: false,
            ..D::cloud(
                k,
                "Custom (OpenAI-compatible)",
                "https://example.invalid",
                "Any endpoint implementing the OpenAI Chat Completions API.",
            )
        },
        PairedDevice => D {
            protocol: Protocol::PairedDevice,
            default_base_url: None,
            discovery: Discovery::Native,
            key_test: KeyTest::ModelsList,
            adapter_ready: false,
            chat: ChatFeatures {
                streaming: false,
                ..ChatFeatures::FULL
            },
            ..D::local(
                k,
                "Paired computer",
                "http://localhost",
                "Another computer of yours. Pair it on the Bridge Network page.",
            )
        },
        Mock => D {
            protocol: Protocol::Mock,
            default_base_url: None,
            discovery: Discovery::Native,
            key_test: KeyTest::ModelsList,
            ..D::local(
                k,
                "Mock (offline test provider)",
                "http://localhost",
                "Deterministic in-process provider. Returns scripted or echoed responses; never contacts a network.",
            )
        },
        _ => return None,
    })
}
