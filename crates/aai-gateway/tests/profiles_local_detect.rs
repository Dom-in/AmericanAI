//! Local runtime detection over real loopback sockets.
//!
//! Each test starts stand-in servers on ephemeral `127.0.0.1` ports that
//! answer like a runtime (shapes from docs/integrations/providers/*.md), and
//! remaps the documented ports to them. Unmapped ports answer "refused"
//! without touching the network, so the user's real local servers are never
//! contacted by the test suite.

mod profiles {
    use aai_gateway::profiles::local_detect::*;
    use async_trait::async_trait;
    use axum::http::{Method, StatusCode, header};
    use axum::response::IntoResponse;
    use axum::routing::any;
    use axum::{Json, Router};
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    type Routes = HashMap<&'static str, (u16, Value)>;

    /// Stand-in server: fixed answers per path, 404 otherwise; records methods.
    async fn stand_in(routes: Routes, methods: Arc<Mutex<Vec<Method>>>) -> u16 {
        let routes = Arc::new(routes);
        let app = Router::new().fallback(any(move |m: Method, uri: axum::http::Uri| {
            let routes = routes.clone();
            let methods = methods.clone();
            async move {
                methods.lock().unwrap().push(m);
                match routes.get(uri.path()) {
                    Some((s, v)) => {
                        (StatusCode::from_u16(*s).unwrap(), Json(v.clone())).into_response()
                    }
                    None => {
                        (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response()
                    }
                }
            }
        }));
        serve(app).await
    }

    async fn serve(app: Router) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        port
    }

    /// The real `LoopbackClient`, with documented ports remapped to stand-ins.
    struct Remap {
        inner: LoopbackClient,
        map: HashMap<u16, u16>,
    }

    #[async_trait]
    impl ProbeHttp for Remap {
        async fn get(&self, port: u16, path: &str) -> Fetched {
            match self.map.get(&port) {
                Some(p) => self.inner.fetch(*p, path).await,
                None => Err(FetchError::Refused),
            }
        }
    }

    async fn run(port: u16, routes: Routes) -> (Finding, Vec<Method>) {
        let methods = Arc::new(Mutex::new(Vec::new()));
        let real = stand_in(routes, methods.clone()).await;
        let client = Remap {
            inner: LoopbackClient::new().unwrap(),
            map: HashMap::from([(port, real)]),
        };
        let plan = PLAN.iter().find(|p| p.port == port).unwrap();
        let f = probe_port(&client, plan).await;
        let m = methods.lock().unwrap().clone();
        (f, m)
    }

    fn found(runtime: Runtime, tentative: bool) -> PortState {
        PortState::Found { runtime, tentative }
    }

    #[test]
    fn profiles_plan_is_the_documented_port_list() {
        let ports: Vec<u16> = PLAN.iter().map(|p| p.port).collect();
        assert_eq!(ports, [11434, 1234, 9931, 8080, 1337, 8000, 4891]);
        assert_eq!(LOOPBACK, "127.0.0.1");
    }

    #[tokio::test]
    async fn profiles_detects_ollama_with_loaded_count_using_get_only() {
        let (f, methods) = run(
            11434,
            Routes::from([
                ("/api/version", (200, json!({"version": "0.12.0"}))),
                (
                    "/api/tags",
                    (
                        200,
                        json!({"models": [{"name": "qwen3:8b"}, {"name": "llama3"}]}),
                    ),
                ),
                ("/api/ps", (200, json!({"models": [{"name": "qwen3:8b"}]}))),
            ]),
        )
        .await;
        assert_eq!(f.state, found(Runtime::Ollama, false));
        assert_eq!(f.models, ["qwen3:8b", "llama3"]);
        assert_eq!(f.loaded, Some(1));
        assert_eq!(f.base_url, "http://127.0.0.1:11434");
        assert!(methods.iter().all(|m| m == Method::GET), "{methods:?}");
    }

    #[tokio::test]
    async fn profiles_tells_localai_from_llama_cpp_on_8080() {
        let models = (200, json!({"object": "list", "data": [{"id": "m"}]}));
        let (f, _) = run(
            8080,
            Routes::from([
                (
                    "/.well-known/localai.json",
                    (200, json!({"version": "v3", "endpoints": {}})),
                ),
                ("/v1/models", models.clone()),
            ]),
        )
        .await;
        assert_eq!(f.state, found(Runtime::LocalAi, false));
        assert_eq!(f.models, ["m"]);

        let (f, _) = run(
            8080,
            Routes::from([
                ("/health", (200, json!({"status": "ok"}))),
                (
                    "/props",
                    (
                        200,
                        json!({"build_info": "b6000-abc", "model_path": "m.gguf"}),
                    ),
                ),
                ("/v1/models", models.clone()),
            ]),
        )
        .await;
        assert_eq!(f.state, found(Runtime::LlamaCpp, false));

        let (f, _) = run(9931, Routes::from([(
            "/health",
            (503, json!({"error": {"code": 503, "message": "Loading model", "type": "unavailable_error"}})),
        )])).await;
        assert_eq!(
            f.state,
            PortState::Loading {
                runtime: Runtime::LlamaCpp
            }
        );

        // Neither fingerprint, but an OpenAI list.
        let (f, _) = run(8080, Routes::from([("/v1/models", models)])).await;
        assert_eq!(f.state, PortState::OpenAiCompatible);
    }

    #[tokio::test]
    async fn profiles_tells_nim_from_vllm_on_8000() {
        let served = (
            200,
            json!({"data": [{"id": "llama", "max_model_len": 8192}]}),
        );
        let (f, _) = run(
            8000,
            Routes::from([
                ("/version", (200, json!({"version": "0.11.0"}))),
                ("/v1/models", served.clone()),
            ]),
        )
        .await;
        assert_eq!(f.state, found(Runtime::Vllm, false));
        assert_eq!(f.loaded, Some(1));

        let (f, _) = run(
            8000,
            Routes::from([
                ("/version", (200, json!({"version": "0.11.0"}))),
                ("/v1/metadata", (200, json!({"modelInfo": []}))),
                ("/v1/models", served),
            ]),
        )
        .await;
        assert_eq!(f.state, found(Runtime::Nim, false));

        // A dev server on 8000 that answers JSON is not labelled.
        let (f, _) = run(
            8000,
            Routes::from([("/version", (200, json!({"app": "x"})))]),
        )
        .await;
        assert_eq!(f.state, PortState::Unknown);
    }

    #[tokio::test]
    async fn profiles_lm_studio_jan_gpt4all_and_keys() {
        let (f, _) = run(1234, Routes::from([(
            "/api/v1/models",
            (200, json!({"models": [{"key": "g", "loaded_instances": [{"id": "g"}]}, {"key": "h", "loaded_instances": []}]})),
        )])).await;
        assert_eq!(f.state, found(Runtime::LmStudio, false));
        assert_eq!((f.models.len(), f.loaded), (2, Some(1)));

        // Older LM Studio: native path 404s, /v1/models answers.
        let (f, _) = run(
            1234,
            Routes::from([("/v1/models", (200, json!({"data": [{"id": "g"}]})))]),
        )
        .await;
        assert_eq!(f.state, found(Runtime::LmStudio, true));

        let (f, _) = run(
            1337,
            Routes::from([("/v1/models", (200, json!({"object": "list", "data": []})))]),
        )
        .await;
        assert_eq!(f.state, found(Runtime::Jan, true));
        let (f, _) = run(
            1337,
            Routes::from([("/v1/models", (401, json!({"error": "key"})))]),
        )
        .await;
        assert_eq!(
            f.state,
            PortState::NeedsKey {
                likely: Some(Runtime::Jan)
            }
        );

        let (f, _) = run(
            4891,
            Routes::from([(
                "/v1/models",
                (
                    200,
                    json!({"data": [{"id": "Llama 3", "owned_by": "humanity"}]}),
                ),
            )]),
        )
        .await;
        assert_eq!(f.state, found(Runtime::Gpt4All, false));
    }

    #[tokio::test]
    async fn profiles_not_running_html_redirect_and_size_cap() {
        let client = Remap {
            inner: LoopbackClient::new().unwrap(),
            map: HashMap::new(),
        };
        let all = detect(&client).await;
        assert_eq!(all.len(), PLAN.len());
        assert!(all.iter().all(|f| f.state == PortState::NotRunning));

        // A real closed port: bind, learn the port, drop the listener.
        let closed = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let lc = LoopbackClient::new().unwrap();
        assert_eq!(
            lc.fetch(closed, "/v1/models").await,
            Err(FetchError::Refused)
        );

        let app = Router::new()
            .route(
                "/html",
                any(|| async { ([(header::CONTENT_TYPE, "text/html")], "<html></html>") }),
            )
            .route(
                "/redirect",
                any(|| async {
                    (
                        StatusCode::FOUND,
                        [(header::LOCATION, "http://example.com/")],
                    )
                        .into_response()
                }),
            )
            .route(
                "/big",
                any(|| async {
                    (
                        [(header::CONTENT_TYPE, "application/json")],
                        vec![b' '; MAX_BODY + 1],
                    )
                        .into_response()
                }),
            );
        let port = serve(app).await;
        let html = lc.fetch(port, "/html").await.unwrap();
        assert_eq!(html.json(), None);
        assert_eq!(
            lc.fetch(port, "/redirect").await.unwrap().status,
            302,
            "redirect followed"
        );
        assert_eq!(lc.fetch(port, "/big").await, Err(FetchError::TooLarge));

        let a = [("/v1/models", lc.fetch(port, "/html").await)];
        assert_eq!(identify(1337, &a), PortState::NotAModelServer);
    }
}
