//! The protocol client: negotiation, discovery and calls over a [`Transport`].
//!
//! The client is dual-era. It probes with `server/discover` (revision
//! 2026-07-28) and falls back to the `initialize` handshake of earlier
//! revisions exactly as the specification's compatibility rules describe:
//! a recognised modern error keeps it modern, anything else (another error,
//! silence) means a legacy server.
//!
//! It declares no client capabilities: no sampling, roots or elicitation. A
//! server that needs them is told so by the protocol, not humoured.

use crate::error::{McpError, McpResult};
use crate::protocol::headers;
use crate::protocol::types::{
    Implementation, Progress, PromptInfo, PromptMessage, RawToolResult, RejectedTool,
    ResourceContents, ResourceInfo, ToolLimits, ToolListing, parse_prompt, parse_prompt_messages,
    parse_resource, parse_resource_contents, parse_tool, parse_tool_result,
};
use crate::protocol::version::{self, Era, meta};
use crate::transport::{Diagnostics, ProtocolState, RequestOptions, ServerEvent, Transport};
use parking_lot::RwLock;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

/// How the client behaves towards one server.
#[derive(Debug, Clone)]
pub struct ClientOptions {
    pub client_name: String,
    pub client_version: String,
    /// Result of an earlier era probe for this server; skips the probe when it still holds.
    pub era_hint: Option<Era>,
    /// How long to wait for `server/discover` before concluding the server is legacy.
    pub probe_timeout: Duration,
    /// Timeout of handshake and listing requests.
    pub request_timeout: Duration,
    pub tool_limits: ToolLimits,
    /// Upper bound on pages followed in any paginated listing.
    pub max_pages: usize,
    /// Upper bound on entries accepted from any listing.
    pub max_items: usize,
    /// Enforce the `x-mcp-header` rules (required on the HTTP transport).
    pub mirror_param_headers: bool,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            client_name: "AmericanAI".into(),
            client_version: env!("CARGO_PKG_VERSION").into(),
            era_hint: None,
            probe_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(30),
            tool_limits: ToolLimits::default(),
            max_pages: 50,
            max_items: 1000,
            mirror_param_headers: false,
        }
    }
}

/// What was agreed with a server. Everything the server reported about
/// itself is untrusted and for display only.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub era: Era,
    pub version: String,
    pub capabilities: Value,
    pub server_info: Option<Implementation>,
    /// The server's usage instructions, raw.
    pub instructions: Option<String>,
}

impl Session {
    fn has_capability(&self, name: &str) -> bool {
        self.capabilities.get(name).is_some_and(|c| !c.is_null())
    }

    fn list_changed(&self, name: &str) -> bool {
        self.capabilities
            .get(name)
            .and_then(|c| c.get("listChanged"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }
}

/// Controls for one tool call.
#[derive(Debug, Clone)]
pub struct CallOptions {
    pub timeout: Duration,
    pub cancel: CancellationToken,
    pub progress: Option<mpsc::UnboundedSender<Progress>>,
}

pub struct McpClient {
    transport: Arc<dyn Transport>,
    options: ClientOptions,
    session: RwLock<Session>,
    /// Serialises re-initialisation after a legacy HTTP session expires.
    reinit: tokio::sync::Mutex<()>,
}

/// One page-following listing: the raw entries plus what went wrong on the way.
struct Listed {
    entries: Vec<Value>,
    ttl_ms: Option<u64>,
    warnings: Vec<String>,
}

impl McpClient {
    /// Negotiate with the server behind `transport`.
    pub async fn connect(transport: Arc<dyn Transport>, options: ClientOptions) -> McpResult<Self> {
        let session = match options.era_hint {
            // A remembered legacy server is initialised directly; if that fails
            // for a reason that could mean "it was upgraded", probe after all.
            Some(Era::Legacy) => match initialize(&*transport, &options).await {
                Ok(session) => session,
                Err(error) if is_definitive(&error) => return Err(error),
                Err(_) => negotiate(&*transport, &options).await?,
            },
            _ => negotiate(&*transport, &options).await?,
        };
        Ok(Self {
            transport,
            options,
            session: RwLock::new(session),
            reinit: tokio::sync::Mutex::new(()),
        })
    }

    pub fn session(&self) -> Session {
        self.session.read().clone()
    }

    pub fn events(&self) -> broadcast::Receiver<ServerEvent> {
        self.transport.events()
    }

    pub fn is_closed(&self) -> bool {
        self.transport.is_closed()
    }

    pub fn diagnostics(&self) -> Diagnostics {
        self.transport.diagnostics()
    }

    pub async fn close(&self) {
        self.transport.close().await;
    }

    fn options_for(&self, timeout: Duration) -> RequestOptions {
        RequestOptions::with_timeout(timeout)
    }

    /// Send a request in the negotiated era and return a completed result.
    async fn request(
        &self,
        method: &str,
        mut params: Map<String, Value>,
        options: RequestOptions,
    ) -> McpResult<Value> {
        let era = self.session.read().era;
        if era == Era::Modern {
            let version = self.session.read().version.clone();
            add_modern_meta(&mut params, &version, &self.options);
        }
        let first = self
            .transport
            .request(method, Value::Object(params.clone()), options.clone())
            .await;
        let result = match first {
            Err(McpError::SessionExpired) => {
                // The request was refused, not executed, so repeating it is safe.
                self.reinitialize().await?;
                self.transport
                    .request(method, Value::Object(params), options)
                    .await?
            }
            other => other?,
        };
        completed(result)
    }

    async fn reinitialize(&self) -> McpResult<()> {
        let _guard = self.reinit.lock().await;
        let session = initialize(&*self.transport, &self.options).await?;
        *self.session.write() = session;
        Ok(())
    }

    /// Follow `nextCursor` until the listing ends, within the configured bounds.
    async fn paginate(&self, method: &str, key: &str) -> McpResult<Listed> {
        let mut listed = Listed {
            entries: Vec::new(),
            ttl_ms: None,
            warnings: Vec::new(),
        };
        let mut cursor: Option<String> = None;
        let mut seen: HashSet<String> = HashSet::new();
        for page in 0.. {
            if page >= self.options.max_pages {
                listed.warnings.push(format!(
                    "{method}: stopped after {} pages",
                    self.options.max_pages
                ));
                break;
            }
            let mut params = Map::new();
            if let Some(cursor) = &cursor {
                params.insert("cursor".into(), Value::String(cursor.clone()));
            }
            let result = self
                .request(
                    method,
                    params,
                    self.options_for(self.options.request_timeout),
                )
                .await?;
            let entries = result
                .get(key)
                .and_then(Value::as_array)
                .ok_or_else(|| McpError::Protocol(format!("{method} result has no {key} array")))?;
            if page == 0 {
                listed.ttl_ms = result.get("ttlMs").and_then(Value::as_u64);
            }
            let room = self.options.max_items.saturating_sub(listed.entries.len());
            listed.entries.extend(entries.iter().take(room).cloned());
            if entries.len() > room {
                listed.warnings.push(format!(
                    "{method}: more than {} entries; the rest were ignored",
                    self.options.max_items
                ));
                break;
            }
            match result
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
            {
                Some(next) if seen.insert(next.to_string()) => cursor = Some(next.to_string()),
                Some(_) => {
                    listed
                        .warnings
                        .push(format!("{method}: the server repeated a pagination cursor"));
                    break;
                }
                None => break,
            }
        }
        Ok(listed)
    }

    /// Fetch and validate the server's complete tool list.
    pub async fn list_tools(&self) -> McpResult<ToolListing> {
        if !self.session.read().has_capability("tools") {
            return Ok(ToolListing::default());
        }
        let listed = self.paginate("tools/list", "tools").await?;
        let mut listing = ToolListing {
            tools: Vec::new(),
            rejected: Vec::new(),
            ttl_ms: listed.ttl_ms,
        };
        listing
            .rejected
            .extend(listed.warnings.into_iter().map(|reason| RejectedTool {
                name: String::new(),
                reason,
            }));
        let mut names: HashSet<String> = HashSet::new();
        for entry in &listed.entries {
            match parse_tool(entry, &self.options.tool_limits) {
                Ok(tool) => {
                    let name = crate::sanitize::sanitize_line(&tool.name, 128);
                    if !names.insert(tool.name.clone()) {
                        listing.rejected.push(RejectedTool {
                            name,
                            reason: "duplicate tool name".into(),
                        });
                    } else if let Err(reason) = self.check_param_headers(&tool.input_schema) {
                        tracing::warn!(tool = %name, %reason, "rejecting a tool with invalid x-mcp-header annotations");
                        listing.rejected.push(RejectedTool { name, reason });
                    } else {
                        listing.tools.push(tool);
                    }
                }
                Err(rejected) => listing.rejected.push(rejected),
            }
        }
        Ok(listing)
    }

    fn check_param_headers(&self, input_schema: &Value) -> Result<(), String> {
        if self.options.mirror_param_headers {
            headers::param_headers(input_schema).map(|_| ())
        } else {
            Ok(())
        }
    }

    /// Call a tool. `input_schema` is the tool's schema as listed; it is needed
    /// on the modern HTTP transport to mirror annotated arguments into headers.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Value,
        input_schema: Option<&Value>,
        call: CallOptions,
    ) -> McpResult<RawToolResult> {
        let arguments = match arguments {
            Value::Null => Value::Object(Map::new()),
            object @ Value::Object(_) => object,
            _ => {
                return Err(McpError::Invalid(
                    "tool arguments must be a JSON object".into(),
                ));
            }
        };
        let mut extra_headers = Vec::new();
        if self.options.mirror_param_headers
            && self.session.read().era == Era::Modern
            && let Some(schema) = input_schema
        {
            extra_headers =
                headers::param_header_values(schema, &arguments).map_err(McpError::Invalid)?;
        }
        let mut params = Map::new();
        params.insert("name".into(), Value::String(name.to_string()));
        params.insert("arguments".into(), arguments);
        let options = RequestOptions {
            timeout: call.timeout,
            cancel: call.cancel,
            progress: call.progress,
            extra_headers,
        };
        let result = self.request("tools/call", params, options).await?;
        parse_tool_result(&result).map_err(McpError::Protocol)
    }

    pub async fn list_resources(&self) -> McpResult<Vec<ResourceInfo>> {
        if !self.session.read().has_capability("resources") {
            return Ok(Vec::new());
        }
        Ok(self
            .paginate("resources/list", "resources")
            .await?
            .entries
            .iter()
            .filter_map(parse_resource)
            .collect())
    }

    pub async fn read_resource(&self, uri: &str) -> McpResult<Vec<ResourceContents>> {
        let mut params = Map::new();
        params.insert("uri".into(), Value::String(uri.to_string()));
        let result = self
            .request(
                "resources/read",
                params,
                self.options_for(self.options.request_timeout),
            )
            .await?;
        let contents = result
            .get("contents")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                McpError::Protocol("resources/read result has no contents array".into())
            })?;
        Ok(contents
            .iter()
            .filter_map(parse_resource_contents)
            .collect())
    }

    pub async fn list_prompts(&self) -> McpResult<Vec<PromptInfo>> {
        if !self.session.read().has_capability("prompts") {
            return Ok(Vec::new());
        }
        Ok(self
            .paginate("prompts/list", "prompts")
            .await?
            .entries
            .iter()
            .filter_map(parse_prompt)
            .collect())
    }

    pub async fn get_prompt(
        &self,
        name: &str,
        arguments: Map<String, Value>,
    ) -> McpResult<Vec<PromptMessage>> {
        let mut params = Map::new();
        params.insert("name".into(), Value::String(name.to_string()));
        params.insert("arguments".into(), Value::Object(arguments));
        let result = self
            .request(
                "prompts/get",
                params,
                self.options_for(self.options.request_timeout),
            )
            .await?;
        Ok(parse_prompt_messages(&result))
    }

    /// Ask to be told when the tool list changes, if the server offers that.
    /// Returns whether a subscription was requested; its fate arrives as
    /// [`ServerEvent`]s.
    pub async fn watch_tool_list(&self) -> McpResult<bool> {
        let session = self.session.read().clone();
        if !session.list_changed("tools") {
            return Ok(false);
        }
        match session.era {
            Era::Modern => {
                let mut params = Map::new();
                params.insert("notifications".into(), json!({"toolsListChanged": true}));
                add_modern_meta(&mut params, &session.version, &self.options);
                self.transport.listen(Some(Value::Object(params))).await?;
            }
            Era::Legacy => self.transport.listen(None).await?,
        }
        Ok(true)
    }
}

/// Errors that say nothing about the server's era and must not trigger a fallback.
fn is_definitive(error: &McpError) -> bool {
    matches!(
        error,
        McpError::Auth { .. }
            | McpError::ConnectionClosed(_)
            | McpError::Spawn(_)
            | McpError::Cancelled
            | McpError::Transport(_)
            | McpError::MessageTooLarge { .. }
    )
}

fn client_info(options: &ClientOptions) -> Value {
    json!({"name": options.client_name, "version": options.client_version})
}

fn add_modern_meta(params: &mut Map<String, Value>, version: &str, options: &ClientOptions) {
    let entry = params
        .entry("_meta")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(map) = entry {
        map.insert(
            meta::PROTOCOL_VERSION.into(),
            Value::String(version.to_string()),
        );
        map.insert(meta::CLIENT_INFO.into(), client_info(options));
        map.insert(meta::CLIENT_CAPABILITIES.into(), Value::Object(Map::new()));
    }
}

/// Accept only finished results. Servers of earlier revisions omit `resultType`.
fn completed(result: Value) -> McpResult<Value> {
    match result.get("resultType").map(|t| t.as_str()) {
        None | Some(Some("complete")) => Ok(result),
        // We declare no client capabilities, so a server has no business asking for input.
        Some(Some("input_required")) => Err(McpError::InputRequired),
        Some(other) => Err(McpError::Protocol(format!(
            "unrecognised resultType {:?}",
            other.unwrap_or("<not a string>")
        ))),
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .take(32)
                .collect()
        })
        .unwrap_or_default()
}

/// Probe with `server/discover`, then pick the lifecycle the server supports.
async fn negotiate(transport: &dyn Transport, options: &ClientOptions) -> McpResult<Session> {
    transport.set_protocol(ProtocolState {
        era: Some(Era::Modern),
        version: Some(version::MODERN.to_string()),
    });
    let mut params = Map::new();
    add_modern_meta(&mut params, version::MODERN, options);
    let probe = transport
        .request(
            "server/discover",
            Value::Object(params),
            RequestOptions::with_timeout(options.probe_timeout),
        )
        .await;
    let offered = match probe {
        Ok(result) => {
            let result = completed(result)?;
            let mut offered = string_list(result.get("supportedVersions"));
            if offered.is_empty() {
                // A discover result at all means a modern server; assume the revision we asked in.
                offered.push(version::MODERN.to_string());
            }
            if offered.iter().any(|v| v == version::MODERN) {
                return Ok(Session {
                    era: Era::Modern,
                    version: version::MODERN.to_string(),
                    capabilities: result
                        .get("capabilities")
                        .cloned()
                        .unwrap_or_else(|| json!({})),
                    server_info: result
                        .get("_meta")
                        .and_then(|m| m.get(meta::SERVER_INFO))
                        .and_then(Implementation::from_value),
                    instructions: result
                        .get("instructions")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
            offered
        }
        Err(McpError::Rpc(rpc)) if rpc.code == version::UNSUPPORTED_PROTOCOL_VERSION => {
            string_list(rpc.data.as_ref().and_then(|d| d.get("supported")))
        }
        Err(McpError::Rpc(rpc)) if version::is_modern_error(rpc.code) => {
            return Err(McpError::Protocol(format!(
                "the server rejected server/discover: {} ({})",
                crate::sanitize::sanitize_line(&rpc.message, 200),
                rpc.code
            )));
        }
        Err(error) if is_definitive(&error) => return Err(error),
        // Any other error, or silence: a legacy server. The fallback is deliberately not keyed to one error code.
        Err(_) => return initialize(transport, options).await,
    };
    // A modern server that does not speak our modern revision: use a legacy one only if it offers one.
    match version::choose(&offered) {
        Some((Era::Legacy, _)) => initialize(transport, options).await,
        _ => Err(McpError::UnsupportedVersion { offered }),
    }
}

/// The `initialize` handshake of revisions up to 2025-11-25.
async fn initialize(transport: &dyn Transport, options: &ClientOptions) -> McpResult<Session> {
    transport.set_protocol(ProtocolState {
        era: Some(Era::Legacy),
        version: None,
    });
    let params = json!({"protocolVersion": version::LEGACY[0], "capabilities": {}, "clientInfo": client_info(options)});
    let result = transport
        .request(
            "initialize",
            params,
            RequestOptions::with_timeout(options.request_timeout),
        )
        .await?;
    let negotiated = result
        .get("protocolVersion")
        .and_then(Value::as_str)
        .ok_or_else(|| McpError::Protocol("initialize result has no protocolVersion".into()))?;
    if !version::is_supported_legacy(negotiated) {
        return Err(McpError::UnsupportedVersion {
            offered: vec![crate::sanitize::sanitize_line(negotiated, 40)],
        });
    }
    transport.set_protocol(ProtocolState {
        era: Some(Era::Legacy),
        version: Some(negotiated.to_string()),
    });
    transport.notify("notifications/initialized", None).await?;
    Ok(Session {
        era: Era::Legacy,
        version: negotiated.to_string(),
        capabilities: result
            .get("capabilities")
            .cloned()
            .unwrap_or_else(|| json!({})),
        server_info: result
            .get("serverInfo")
            .and_then(Implementation::from_value),
        instructions: result
            .get("instructions")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_results_are_accepted() {
        assert!(completed(json!({"tools": []})).is_ok());
        assert!(completed(json!({"resultType": "complete"})).is_ok());
        assert!(matches!(
            completed(json!({"resultType": "input_required", "inputRequests": {}})),
            Err(McpError::InputRequired)
        ));
        assert!(matches!(
            completed(json!({"resultType": "mystery"})),
            Err(McpError::Protocol(_))
        ));
        assert!(matches!(
            completed(json!({"resultType": 5})),
            Err(McpError::Protocol(_))
        ));
    }

    #[test]
    fn modern_requests_carry_the_required_meta() {
        let mut params = Map::new();
        params.insert("_meta".into(), json!({"progressToken": 4}));
        add_modern_meta(&mut params, version::MODERN, &ClientOptions::default());
        let meta_map = &params["_meta"];
        assert_eq!(meta_map[meta::PROTOCOL_VERSION], "2026-07-28");
        assert_eq!(meta_map[meta::CLIENT_CAPABILITIES], json!({}));
        assert_eq!(meta_map[meta::CLIENT_INFO]["name"], "AmericanAI");
        assert_eq!(meta_map["progressToken"], 4);
    }
}
