//! Safe auto-detection of local model servers, following
//! docs/integrations/providers/LOCAL_DETECTION.md ("Rules" 1-12, "Default
//! ports and probes", "Outcomes shown to the user").
//!
//! Pure planner/fingerprinter ([`PLAN`], [`identify`], [`models_of`]) plus
//! an async [`detect`] over any [`ProbeHttp`]; [`LoopbackClient`] is the real
//! one. Runs only when the owner asks (rule 10); never polls, starts,
//! installs, loads or POSTs (rules 4-6); only reports (rule 12).

pub use super::local_probe::LoopbackClient;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

/// Rule 1: the literal loopback address, never the name `localhost`.
pub const LOOPBACK: &str = "127.0.0.1";
/// Rule 3: connect and whole-request timeouts. Rule 9: body cap.
pub const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
pub const REQUEST_TIMEOUT: Duration = Duration::from_millis(1500);
pub const MAX_BODY: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    Ollama,
    LmStudio,
    LlamaCpp,
    Jan,
    Vllm,
    LocalAi,
    Gpt4All,
    /// Self-hosted NVIDIA NIM (nvidia-nim.md: examples use port 8000).
    Nim,
}

/// One port and the read-only GETs that fingerprint it (rule 2: fixed list).
#[derive(Debug, Clone, Copy)]
pub struct PortPlan {
    pub port: u16,
    pub candidates: &'static [Runtime],
    pub fingerprint_paths: &'static [&'static str],
}

/// "Default ports and probes" table. 8080 sends both the LocalAI and the
/// llama.cpp probes (GW-14); 8000 sends vLLM's and NIM's (GW-34).
pub const PLAN: &[PortPlan] = &[
    PortPlan {
        port: 11434,
        candidates: &[Runtime::Ollama],
        fingerprint_paths: &["/api/version"],
    },
    PortPlan {
        port: 1234,
        candidates: &[Runtime::LmStudio],
        fingerprint_paths: &["/api/v1/models"],
    },
    PortPlan {
        port: 9931,
        candidates: &[Runtime::LlamaCpp],
        fingerprint_paths: &["/health", "/props"],
    },
    PortPlan {
        port: 8080,
        candidates: &[Runtime::LocalAi, Runtime::LlamaCpp],
        fingerprint_paths: &["/.well-known/localai.json", "/health", "/props"],
    },
    PortPlan {
        port: 1337,
        candidates: &[Runtime::Jan],
        fingerprint_paths: &["/v1/models"],
    },
    PortPlan {
        port: 8000,
        candidates: &[Runtime::Vllm, Runtime::Nim],
        fingerprint_paths: &["/version", "/v1/metadata", "/v1/models"],
    },
    PortPlan {
        port: 4891,
        candidates: &[Runtime::Gpt4All],
        fingerprint_paths: &["/v1/models"],
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// Connection refused: nothing listening.
    Refused,
    Timeout,
    /// Body above [`MAX_BODY`] (rule 9).
    TooLarge,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponse {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

impl FetchResponse {
    /// Rule 9: only `application/json` that parses counts.
    pub fn json(&self) -> Option<Value> {
        let ct = self.content_type.as_deref()?.to_ascii_lowercase();
        if !ct.starts_with("application/json") {
            return None;
        }
        serde_json::from_slice(&self.body).ok()
    }
}

pub type Fetched = Result<FetchResponse, FetchError>;

/// Injected HTTP client. Implementations must GET `http://127.0.0.1:<port><path>`
/// with no proxy, no redirects, no credentials, short timeouts and a capped
/// body (rules 1, 3, 4, 7, 8, 9).
#[async_trait]
pub trait ProbeHttp: Send + Sync {
    async fn get(&self, port: u16, path: &str) -> Fetched;
}

/// "Outcomes shown to the user".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PortState {
    NotRunning,
    NotResponding,
    /// `tentative`: the answer fits but no unique field proves it (Jan; LM
    /// Studio via `/v1/models`; llama.cpp without `/props` `build_info`).
    Found {
        runtime: Runtime,
        tentative: bool,
    },
    Loading {
        runtime: Runtime,
    },
    /// 401/403: a server is here and wants a key (rule 8).
    NeedsKey {
        likely: Option<Runtime>,
    },
    OpenAiCompatible,
    Unknown,
    /// Non-JSON answer: "not shown".
    NotAModelServer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub port: u16,
    /// Suggested base URL for a user-confirmed account (rule 12).
    pub base_url: String,
    pub state: PortState,
    pub models: Vec<String>,
    /// Loaded model count, where the runtime reports it.
    pub loaded: Option<usize>,
}

type Answers = Vec<(&'static str, Fetched)>;

fn ok_json(a: &[(&'static str, Fetched)], path: &str) -> Option<Value> {
    a.iter()
        .find(|(p, _)| *p == path)
        .and_then(|(_, r)| r.as_ref().ok())
        .filter(|r| r.status == 200)
        .and_then(FetchResponse::json)
}

fn status_of(a: &[(&'static str, Fetched)], path: &str) -> Option<u16> {
    a.iter()
        .find(|(p, _)| *p == path)
        .and_then(|(_, r)| r.as_ref().ok())
        .map(|r| r.status)
}

fn list(v: &Option<Value>, key: &str) -> Vec<Value> {
    v.as_ref()
        .and_then(|v| v[key].as_array().cloned())
        .unwrap_or_default()
}

/// Pure fingerprinting of one port's answers (rule 11).
pub fn identify(port: u16, a: &[(&'static str, Fetched)]) -> PortState {
    use Runtime::*;
    let found = |runtime, tentative| PortState::Found { runtime, tentative };
    let models = ok_json(a, "/v1/models");
    let data = list(&models, "data");
    match port {
        // ollama.md "Status page": `{"version": "<x.y.z>"}`.
        11434 if ok_json(a, "/api/version").is_some_and(|v| v["version"].is_string()) => {
            return found(Ollama, false);
        }
        // lm-studio.md "Detection": `models[]` entries with `loaded_instances`.
        1234 => {
            let native = list(&ok_json(a, "/api/v1/models"), "models");
            if native.iter().any(|m| m["loaded_instances"].is_array()) {
                return found(LmStudio, false);
            }
            // Fallback for versions before 0.4.0 when the native path 404s.
            if status_of(a, "/api/v1/models") == Some(404) && models.is_some() {
                return found(LmStudio, true);
            }
        }
        8080 | 9931 => {
            // localai.md "Detection": `version` and `endpoints` (public even with auth).
            let localai = ok_json(a, "/.well-known/localai.json");
            if port == 8080
                && localai.is_some_and(|v| v["version"].is_string() && v["endpoints"].is_object())
            {
                return found(LocalAi, false);
            }
            // llama-cpp.md "Detection": `{"status":"ok"}`, or 503 `unavailable_error`.
            if ok_json(a, "/health").is_some_and(|v| v["status"] == "ok") {
                let props = ok_json(a, "/props").is_some_and(|v| v["build_info"].is_string());
                return found(LlamaCpp, !props);
            }
            let loading = a.iter().any(|(p, r)| {
                *p == "/health"
                    && r.as_ref().is_ok_and(|r| {
                        r.status == 503
                            && r.json()
                                .is_some_and(|v| v["error"]["type"] == "unavailable_error")
                    })
            });
            if loading {
                return PortState::Loading { runtime: LlamaCpp };
            }
        }
        8000 => {
            // GW-34: `/v1/metadata` is NIM-specific (nvidia-nim.md). Checked
            // first: NIM may run vLLM underneath.
            if ok_json(a, "/v1/metadata").is_some_and(|v| v.is_object()) {
                return found(Nim, false);
            }
            // vllm.md "Detection": `/version` JSON and `max_model_len` entries.
            if ok_json(a, "/version").is_some_and(|v| v.is_object()) {
                if data.iter().any(|m| m["max_model_len"].is_u64()) {
                    return found(Vllm, false);
                }
                if matches!(status_of(a, "/v1/models"), Some(401 | 403)) {
                    return PortState::NeedsKey { likely: Some(Vllm) };
                }
            }
        }
        // jan.md "Detection": no unique field, so tentative.
        1337 if models.as_ref().is_some_and(|v| v["object"] == "list") => return found(Jan, true),
        // gpt4all.md "Detection": `owned_by: "humanity"`.
        4891 if data.iter().any(|m| m["owned_by"] == "humanity") => return found(Gpt4All, false),
        _ => {}
    }
    let answers: Vec<&FetchResponse> = a.iter().filter_map(|(_, r)| r.as_ref().ok()).collect();
    if answers.iter().any(|r| matches!(r.status, 401 | 403)) {
        let likely = match port {
            1234 => Some(LmStudio),
            1337 => Some(Jan),
            11434 => Some(Ollama),
            4891 => Some(Gpt4All),
            _ => None,
        };
        return PortState::NeedsKey { likely };
    }
    if !data.is_empty() || models.as_ref().is_some_and(|v| v["data"].is_array()) {
        return PortState::OpenAiCompatible;
    }
    if answers.is_empty() {
        let timed_out = a.iter().any(|(_, r)| r == &Err(FetchError::Timeout));
        let refused = a.iter().all(|(_, r)| r == &Err(FetchError::Refused));
        return match (refused, timed_out) {
            (true, _) => PortState::NotRunning,
            (_, true) => PortState::NotResponding,
            _ => PortState::Unknown,
        };
    }
    if answers
        .iter()
        .any(|r| (200..300).contains(&r.status) && r.json().is_some())
    {
        PortState::Unknown
    } else {
        PortState::NotAModelServer
    }
}

/// Model-listing GETs to send after identification ("Then (models)" column).
pub fn models_paths(state: &PortState) -> &'static [&'static str] {
    match state {
        PortState::Found {
            runtime: Runtime::Ollama,
            ..
        } => &["/api/tags", "/api/ps"],
        PortState::Found {
            runtime: Runtime::LmStudio,
            ..
        } => &[],
        PortState::Found { .. } | PortState::Loading { .. } => &["/v1/models"],
        // "If neither matches but /v1/models returns an OpenAI list ..." and
        // LM Studio's 404 fallback.
        PortState::Unknown | PortState::NotAModelServer => &["/v1/models"],
        _ => &[],
    }
}

/// Pure: model ids and loaded count from the answers.
pub fn models_of(state: &PortState, a: &[(&'static str, Fetched)]) -> (Vec<String>, Option<usize>) {
    let ids = |items: &[Value], key: &str| -> Vec<String> {
        items
            .iter()
            .filter_map(|m| m[key].as_str().map(str::to_string))
            .collect()
    };
    let data = list(&ok_json(a, "/v1/models"), "data");
    match state {
        PortState::Found {
            runtime: Runtime::Ollama,
            ..
        } => {
            let tags = list(&ok_json(a, "/api/tags"), "models");
            let ps = ok_json(a, "/api/ps").map(|v| v["models"].as_array().map_or(0, Vec::len));
            (ids(&tags, "name"), ps)
        }
        PortState::Found {
            runtime: Runtime::LmStudio,
            ..
        } => {
            let native = list(&ok_json(a, "/api/v1/models"), "models");
            if native.is_empty() {
                return (ids(&data, "id"), None);
            }
            let loaded = native
                .iter()
                .filter(|m| {
                    m["loaded_instances"]
                        .as_array()
                        .is_some_and(|i| !i.is_empty())
                })
                .count();
            (ids(&native, "key"), Some(loaded))
        }
        // vllm.md: every listed model is loaded.
        PortState::Found {
            runtime: Runtime::Vllm,
            ..
        } => (ids(&data, "id"), Some(data.len())),
        _ => (ids(&data, "id"), None),
    }
}

fn base_url(port: u16, state: &PortState) -> String {
    match state {
        PortState::Found {
            runtime: Runtime::Ollama,
            ..
        } => format!("http://{LOOPBACK}:{port}"),
        _ => format!("http://{LOOPBACK}:{port}/v1"),
    }
}

async fn fetch_all<C: ProbeHttp + ?Sized>(
    c: &C,
    port: u16,
    paths: &[&'static str],
    a: &mut Answers,
) {
    let todo: Vec<&'static str> = paths
        .iter()
        .copied()
        .filter(|p| a.iter().all(|(q, _)| q != p))
        .collect();
    let got = futures::future::join_all(todo.iter().map(|p| c.get(port, p))).await;
    a.extend(todo.into_iter().zip(got));
}

/// Probe one planned port: fingerprint GETs, then model GETs.
pub async fn probe_port<C: ProbeHttp + ?Sized>(client: &C, plan: &PortPlan) -> Finding {
    let mut a = Answers::new();
    fetch_all(client, plan.port, plan.fingerprint_paths, &mut a).await;
    let mut state = identify(plan.port, &a);
    let more = models_paths(&state);
    if !more.is_empty() {
        fetch_all(client, plan.port, more, &mut a).await;
        if matches!(state, PortState::Unknown | PortState::NotAModelServer) {
            state = identify(plan.port, &a);
        }
    }
    let (models, loaded) = models_of(&state, &a);
    Finding {
        port: plan.port,
        base_url: base_url(plan.port, &state),
        state,
        models,
        loaded,
    }
}

/// Run the whole pass, all ports in parallel (rule 3). Call only on the
/// owner's request (rule 10).
pub async fn detect<C: ProbeHttp + ?Sized>(client: &C) -> Vec<Finding> {
    futures::future::join_all(PLAN.iter().map(|p| probe_port(client, p))).await
}
