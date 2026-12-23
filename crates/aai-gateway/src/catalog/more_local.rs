//! Local model servers added in 0.1.5: they run on the owner's computer, so
//! there is no charge per message. Addresses are the defaults in each
//! project's own documentation (URL beside each entry, read on 2026-12-22).

use super::hosts::{get, list};
use super::{Discovery, ProviderDescriptor, ProviderKind};

pub(super) fn descriptor(k: ProviderKind) -> Option<ProviderDescriptor> {
    use ProviderDescriptor as D;
    use ProviderKind::*;
    Some(match k {
        // https://docs.mozilla.ai/llamafile/using-llamafile/api.md: default
        // http://127.0.0.1:8080, OpenAI routes under /v1, GET /v1/models.
        Llamafile => D::local(
            k,
            "llamafile",
            "http://127.0.0.1:8080/v1",
            "A llamafile started with --server. Uses port 8080, like llama.cpp. If you started it with --api-key, enter that key here. Runs on this computer: no charge per message.",
        ),
        // https://github.com/LostRuins/koboldcpp/wiki: port 5001, /v1/chat/completions.
        // /v1/models is not documented there, so models are typed in; the
        // documented native GET /api/v1/model checks the server answers.
        KoboldCpp => D {
            discovery: Discovery::Manual,
            key_test: get("../api/v1/model"),
            ..D::local(
                k,
                "KoboldCpp",
                "http://localhost:5001/v1",
                "The KoboldCpp server. Type the name of the model it has loaded. If you set --password, enter it as the key. Runs on this computer: no charge per message.",
            )
        },
        // https://github.com/oobabooga/text-generation-webui/wiki/12-%E2%80%90-OpenAI-API:
        // --api, port 5000, /v1/models.
        TextGenWebUi => D::local(
            k,
            "text-generation-webui",
            "http://127.0.0.1:5000/v1",
            "text-generation-webui started with --api. If you set --api-key, enter it here. Runs on this computer: no charge per message.",
        ),
        // https://docs.docker.com/ai/model-runner/api-reference/: host TCP access,
        // http://localhost:12434/engines/v1, GET /engines/v1/models, no key.
        DockerModelRunner => D::local(
            k,
            "Docker Model Runner",
            "http://localhost:12434/engines/v1",
            "Docker's model runner. Turn on host-side TCP access in Docker Desktop first. Runs on this computer: no charge per message.",
        ),
        // https://lemonade-server.ai/docs/api/openai/: port 13305, /v1/models.
        Lemonade => D::local(
            k,
            "Lemonade Server",
            "http://localhost:13305/v1",
            "AMD's Lemonade Server. Lists downloaded models. If you set LEMONADE_API_KEY, enter it here. Runs on this computer: no charge per message.",
        ),
        // https://learn.microsoft.com/en-us/azure/foundry-local/reference/reference-rest:
        // the port changes on every start ("never hardcode the port"), and
        // GET /openai/models returns a plain array of model ids.
        FoundryLocal => D {
            default_base_url: None,
            base_url_template: Some("http://localhost:{port}/v1"),
            discovery: list("../openai/models"),
            ..D::local(
                k,
                "Foundry Local",
                "http://localhost",
                "Microsoft Foundry Local (preview). Its port changes on every start: run \"foundry server status\" and enter the address it shows, ending in /v1. Runs on this computer: no charge per message.",
            )
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Endpoint, KeyTest};

    #[test]
    fn local_servers_need_no_key_and_cost_nothing() {
        use ProviderKind::*;
        for k in [
            Llamafile,
            KoboldCpp,
            TextGenWebUi,
            DockerModelRunner,
            Lemonade,
            FoundryLocal,
        ] {
            let d = descriptor(k).unwrap();
            assert!(d.local && !d.requires_api_key, "{k:?}");
            assert!(!d.key_test.costs_money(), "{k:?}");
            assert!(k.is_local_server(), "{k:?}");
        }
    }

    #[test]
    fn documented_paths() {
        use ProviderKind::*;
        assert_eq!(
            KoboldCpp.descriptor().key_test,
            KeyTest::Get {
                endpoint: Endpoint::Relative("../api/v1/model")
            }
        );
        let foundry = FoundryLocal.descriptor();
        assert_eq!(foundry.default_base_url, None);
        assert_eq!(foundry.discovery, list("../openai/models"));
        assert_eq!(
            DockerModelRunner.descriptor().default_base_url,
            Some("http://localhost:12434/engines/v1")
        );
    }
}
