//! Finding the sign-in service of a server: protected resource metadata
//! (RFC 9728), then the service's own metadata (RFC 8414 or OpenID Connect
//! Discovery), as the MCP authorisation specification of 2026-07-28 orders.

use super::challenge::{Challenge, scopes};
use super::net::Net;
use crate::error::{McpError, McpResult};
use crate::protocol::jsonrpc;
use crate::protocol::version;
use reqwest::{StatusCode, Url};
use serde_json::{Value, json};

/// Everything learned before the browser is opened.
#[derive(Debug, Clone)]
pub(super) struct Discovered {
    /// The `resource` value to ask a token for.
    pub resource: String,
    /// Scopes to ask for, least privilege first (see [`discover`]).
    pub scopes: Vec<String>,
    pub service: Service,
}

/// The sign-in service (authorisation server), from its validated metadata.
#[derive(Debug, Clone)]
pub(super) struct Service {
    pub issuer: String,
    pub authorization_endpoint: Url,
    pub token_endpoint: Url,
    pub registration_endpoint: Option<Url>,
    pub revocation_endpoint: Option<Url>,
    pub iss_promised: bool,
    /// `token_endpoint_auth_methods_supported`, if given.
    pub auth_methods: Option<Vec<String>>,
    offers_offline_access: bool,
}

fn no(text: impl Into<String>) -> McpError {
    McpError::SignIn(text.into())
}

fn text<'a>(document: &'a Value, field: &str) -> Option<&'a str> {
    document.get(field).and_then(Value::as_str)
}

fn strings(document: &Value, field: &str) -> Option<Vec<String>> {
    Some(
        document
            .get(field)?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .take(1000)
            .collect(),
    )
}

/// Ask the server what it needs, then follow its answer.
pub(super) async fn discover(net: &Net, server: &Url) -> McpResult<Discovered> {
    let body = jsonrpc::request(
        1,
        "server/discover",
        json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": version::MODERN } }),
    );
    let response = net.probe(server.clone(), &body).await?;
    // Some servers list their tools to anyone and ask for a sign-in later,
    // so another status is not the end: the well-known address decides.
    let challenge = if response.status() == StatusCode::UNAUTHORIZED {
        Challenge::from_headers(response.headers())
    } else {
        Challenge::default()
    };
    drop(response);

    let metadata = resource_metadata(net, server, &challenge).await?;
    let resource = text(&metadata, "resource")
        .ok_or_else(|| no("the server's sign-in information names no resource"))?
        .to_string();
    if !covers(&resource, server) {
        return Err(no(
            "the server's sign-in information is for a different address",
        ));
    }
    // Several may be listed; each works on its own (RFC 9728, section 7.6).
    let issuer = strings(&metadata, "authorization_servers")
        .and_then(|all| all.into_iter().next())
        .ok_or_else(|| no("the server names no sign-in service"))?;
    let service = service(net, &issuer).await?;

    let mut wanted = if challenge.scopes.is_empty() {
        scopes(
            &strings(&metadata, "scopes_supported")
                .unwrap_or_default()
                .join(" "),
        )
    } else {
        challenge.scopes
    };
    // Without it many services give no refresh token, and the owner would
    // have to sign in again every hour.
    if service.offers_offline_access && !wanted.iter().any(|s| s == "offline_access") {
        wanted.push("offline_access".into());
    }
    Ok(Discovered {
        resource,
        scopes: wanted,
        service,
    })
}

/// `<origin>/.well-known/<name><path>`
fn well_known(base: &Url, name: &str, path: &str) -> Url {
    let mut url = base.clone();
    url.set_query(None);
    url.set_fragment(None);
    url.set_path(&format!("/.well-known/{name}{path}"));
    url
}

async fn resource_metadata(net: &Net, server: &Url, challenge: &Challenge) -> McpResult<Value> {
    if let Some(address) = &challenge.resource_metadata {
        let url = net.check("the server's sign-in information address", address)?;
        return net
            .document(url)
            .await?
            .ok_or_else(|| no("the server's sign-in information could not be read"));
    }
    let path = server.path().trim_end_matches('/');
    let mut candidates = vec![well_known(server, "oauth-protected-resource", path)];
    if !path.is_empty() {
        candidates.push(well_known(server, "oauth-protected-resource", ""));
    }
    for url in candidates {
        if let Some(found) = net.document(url).await? {
            return Ok(found);
        }
    }
    Err(no(
        "this server does not offer browser sign-in. It may need a token or no sign-in at all",
    ))
}

/// Whether `resource` is the server's address or a part of the path above it
/// on the same host. A token is only ever sent to `server`.
fn covers(resource: &str, server: &Url) -> bool {
    let Ok(url) = Url::parse(resource) else {
        return false;
    };
    let path = url.path().trim_end_matches('/');
    url.origin() == server.origin()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && (url.query().is_none() || url.query() == server.query())
        && server
            .path()
            .strip_prefix(path)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

async fn service(net: &Net, issuer: &str) -> McpResult<Service> {
    let url = net.check("the sign-in service", issuer)?;
    if url.query().is_some() {
        return Err(no("the sign-in service's name is not valid"));
    }
    let path = url.path().trim_end_matches('/');
    let mut candidates = vec![
        well_known(&url, "oauth-authorization-server", path),
        well_known(&url, "openid-configuration", path),
    ];
    if !path.is_empty() {
        let mut appended = url.clone();
        appended.set_path(&format!("{path}/.well-known/openid-configuration"));
        candidates.push(appended);
    }
    for candidate in candidates {
        if let Some(document) = net.document(candidate).await? {
            return validated(net, issuer, &document);
        }
    }
    Err(no("the sign-in service does not describe itself"))
}

fn validated(net: &Net, issuer: &str, document: &Value) -> McpResult<Service> {
    if text(document, "issuer") != Some(issuer) {
        return Err(no("the sign-in service gives a different name for itself"));
    }
    let endpoint = |field: &str, what: &str| -> McpResult<Option<Url>> {
        text(document, field)
            .map(|a| net.check(what, a))
            .transpose()
    };
    let methods = strings(document, "code_challenge_methods_supported").unwrap_or_default();
    if !methods.iter().any(|m| m == aai_oauth::Pkce::METHOD) {
        return Err(no(
            "the sign-in service does not support the protection (PKCE S256) that the MCP standard requires",
        ));
    }
    Ok(Service {
        issuer: issuer.to_string(),
        authorization_endpoint: endpoint("authorization_endpoint", "the sign-in page")?
            .ok_or_else(|| no("the sign-in service has no sign-in page"))?,
        token_endpoint: endpoint("token_endpoint", "the token address")?
            .ok_or_else(|| no("the sign-in service has no token address"))?,
        registration_endpoint: endpoint("registration_endpoint", "the registration address")?,
        revocation_endpoint: endpoint("revocation_endpoint", "the sign-out address")?,
        iss_promised: document
            .get("authorization_response_iss_parameter_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        auth_methods: strings(document, "token_endpoint_auth_methods_supported"),
        offers_offline_access: strings(document, "scopes_supported")
            .is_some_and(|s| s.iter().any(|s| s == "offline_access")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resource_covers_its_own_path_only() {
        let server = Url::parse("https://mcp.example.com/team/mcp").unwrap();
        for ok in [
            "https://mcp.example.com/team/mcp",
            "https://MCP.example.com/team/",
            "https://mcp.example.com",
            "https://mcp.example.com/",
        ] {
            assert!(covers(ok, &server), "{ok}");
        }
        for bad in [
            "https://mcp.example.com/te",
            "https://mcp.example.com/team/mcp/other",
            "https://mcp.example.com:8443/team/mcp",
            "http://mcp.example.com/team/mcp",
            "https://example.com/team/mcp",
            "https://mcp.example.com/team/mcp#x",
            "https://mcp.example.com/team/mcp?x=1",
            "mcp.example.com",
        ] {
            assert!(!covers(bad, &server), "{bad}");
        }
    }

    #[test]
    fn well_known_addresses_keep_the_path_behind() {
        let url = Url::parse("https://auth.example.com/tenant1?x=1").unwrap();
        assert_eq!(
            well_known(&url, "oauth-authorization-server", "/tenant1").as_str(),
            "https://auth.example.com/.well-known/oauth-authorization-server/tenant1"
        );
    }
}
