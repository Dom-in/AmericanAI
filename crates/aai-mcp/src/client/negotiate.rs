//! Era negotiation: `server/discover` first, then the legacy `initialize` handshake.

use super::*;

/// Errors that say nothing about the server's era and must not trigger a fallback.
pub(super) fn is_definitive(error: &McpError) -> bool {
    matches!(
        error,
        McpError::Auth { .. }
            | McpError::SignInNeeded
            | McpError::SignIn(_)
            | McpError::ConnectionClosed(_)
            | McpError::Spawn(_)
            | McpError::Cancelled
            | McpError::Transport(_)
            | McpError::MessageTooLarge { .. }
    )
}

pub(super) fn client_info(options: &ClientOptions) -> Value {
    json!({"name": options.client_name, "version": options.client_version})
}

pub(super) fn add_modern_meta(
    params: &mut Map<String, Value>,
    version: &str,
    options: &ClientOptions,
) {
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
pub(super) fn completed(result: Value) -> McpResult<Value> {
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

pub(super) fn string_list(value: Option<&Value>) -> Vec<String> {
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
pub(super) async fn negotiate(
    transport: &dyn Transport,
    options: &ClientOptions,
) -> McpResult<Session> {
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
pub(super) async fn initialize(
    transport: &dyn Transport,
    options: &ClientOptions,
) -> McpResult<Session> {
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
