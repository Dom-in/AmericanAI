//! Amazon Bedrock adapter: the native Converse / ConverseStream API.
//!
//! Facts and sources: docs/integrations/providers/amazon-bedrock.md.
//! - Chat: `POST https://bedrock-runtime.{region}.amazonaws.com/model/{modelId}/converse`
//!   and `.../converse-stream` (AWS event-stream binary framing, not SSE).
//! - Discovery: `GET https://bedrock.{region}.amazonaws.com/foundation-models`
//!   plus `GET .../inference-profiles`. Neither reports context windows or
//!   prices, so those stay `None` (owner overrides fill them in).
//! - Auth: a Bedrock API key as `Authorization: Bearer`, or IAM access keys
//!   (with an optional STS session token) signed with AWS SigV4, service
//!   `bedrock`, in the account's region (`sigv4.rs`).
//!
//! Credentials are passed in by the caller; this module never logs them and
//! redacts them from error text.

pub(crate) mod cache;
pub(crate) mod convert;
mod errors;
pub mod eventstream;
mod sha256;
mod sigv4;
mod stream;

use crate::error::ProviderError;
use crate::provider::{EventStream, ModelProvider, ProviderResult};
use crate::types::*;
use async_trait::async_trait;
use reqwest::Method;
use reqwest::header::HeaderValue;
use serde_json::Value;

/// SigV4 service name for both the runtime and the control plane.
const SIGNING_SERVICE: &str = "bedrock";

/// At most this many ListInferenceProfiles pages are read per discovery.
const MAX_PROFILE_PAGES: usize = 20;

/// How requests to Bedrock are authenticated.
#[derive(Clone)]
pub enum BedrockCredentials {
    /// A Bedrock API key (short- or long-term), sent as a Bearer token.
    ApiKey(String),
    /// IAM access keys, signed per request with AWS SigV4. `session_token`
    /// is the STS token that comes with temporary credentials.
    SigV4 {
        access_key_id: String,
        secret_access_key: String,
        session_token: Option<String>,
    },
}

impl std::fmt::Debug for BedrockCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ApiKey(_) => f.write_str("ApiKey([redacted])"),
            Self::SigV4 { .. } => f.write_str("SigV4([redacted])"),
        }
    }
}

#[derive(Clone)]
pub struct BedrockProvider {
    client: reqwest::Client,
    region: String,
    runtime_base: String,
    control_base: String,
    credentials: BedrockCredentials,
}

impl std::fmt::Debug for BedrockProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BedrockProvider")
            .field("region", &self.region)
            .field("runtime_base", &self.runtime_base)
            .field("control_base", &self.control_base)
            .field("credentials", &self.credentials)
            .finish()
    }
}

impl BedrockProvider {
    /// Provider for the public AWS endpoints of `region` (for example `us-east-1`).
    pub fn new(
        client: reqwest::Client,
        region: &str,
        credentials: BedrockCredentials,
    ) -> ProviderResult<Self> {
        validate_region(region)?;
        Ok(Self::with_endpoints(
            client,
            region,
            &runtime_endpoint(region),
            &control_endpoint(region),
            credentials,
        ))
    }

    /// Provider with explicit base URLs (VPC endpoints, FIPS hosts, or a
    /// loopback stand-in in tests). The region goes into the SigV4 scope; it
    /// is checked with [`validate_region`] when a request is signed.
    pub fn with_endpoints(
        client: reqwest::Client,
        region: &str,
        runtime_base: &str,
        control_base: &str,
        credentials: BedrockCredentials,
    ) -> Self {
        Self {
            client,
            region: region.to_string(),
            runtime_base: runtime_base.trim_end_matches('/').to_string(),
            control_base: control_base.trim_end_matches('/').to_string(),
            credentials,
        }
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    /// The text to scrub from error messages.
    fn secret(&self) -> &str {
        match &self.credentials {
            BedrockCredentials::ApiKey(k) => k,
            BedrockCredentials::SigV4 {
                secret_access_key, ..
            } => secret_access_key,
        }
    }

    /// Build an authenticated request. The JSON body is serialised here so
    /// that the bytes sent are the bytes hashed for SigV4.
    fn request(
        &self,
        method: Method,
        url: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
        accept: Option<&str>,
    ) -> ProviderResult<reqwest::RequestBuilder> {
        let mut full = url.to_string();
        for (i, (k, v)) in query.iter().enumerate() {
            full.push(if i == 0 { '?' } else { '&' });
            full.push_str(&sigv4::uri_encode(k, false));
            full.push('=');
            full.push_str(&sigv4::uri_encode(v, false));
        }
        let body = body
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|e| ProviderError::InvalidRequest(format!("request body: {e}")))?;
        let mut rb = self.client.request(method.clone(), &full);
        if let Some(a) = accept {
            rb = rb.header("accept", a);
        }
        if let Some(b) = &body {
            rb = rb
                .header("content-type", "application/json")
                .body(b.clone());
        }
        match &self.credentials {
            BedrockCredentials::ApiKey(k) if k.trim().is_empty() => Err(
                ProviderError::MissingCredential("Bedrock API key is empty".into()),
            ),
            // `bearer_auth` marks the header sensitive, so it is hidden from Debug output.
            BedrockCredentials::ApiKey(k) => Ok(rb.bearer_auth(k.trim())),
            BedrockCredentials::SigV4 {
                access_key_id,
                secret_access_key,
                session_token,
            } => {
                let creds = sigv4_credentials(access_key_id, secret_access_key, session_token)?;
                validate_region(&self.region)?;
                let parsed = reqwest::Url::parse(url).map_err(|_| {
                    ProviderError::InvalidRequest(format!("not a valid Bedrock URL: {url}"))
                })?;
                let host = match (parsed.host_str(), parsed.port()) {
                    (Some(h), Some(port)) => format!("{h}:{port}"),
                    (Some(h), None) => h.to_string(),
                    (None, _) => {
                        return Err(ProviderError::InvalidRequest(format!(
                            "Bedrock URL has no host: {url}"
                        )));
                    }
                };
                let mut headers = vec![("host".to_string(), host)];
                if let Some(a) = accept {
                    headers.push(("accept".into(), a.into()));
                }
                if body.is_some() {
                    headers.push(("content-type".into(), "application/json".into()));
                }
                let query: Vec<(String, String)> = query
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                let signed = sigv4::sign(
                    &sigv4::Request {
                        method: method.as_str(),
                        path: parsed.path(),
                        query: &query,
                        headers: &headers,
                        body: body.as_deref().unwrap_or_default(),
                    },
                    &creds,
                    &self.region,
                    SIGNING_SERVICE,
                    &sigv4::amz_date(chrono::Utc::now()),
                    true,
                );
                for (name, value) in signed.headers {
                    // The message never includes the value: it may be the token.
                    let mut v = HeaderValue::from_str(&value).map_err(|_| {
                        ProviderError::MissingCredential(format!(
                            "the AWS credentials contain characters not allowed in the {name} header"
                        ))
                    })?;
                    if matches!(name, "authorization" | "x-amz-security-token") {
                        v.set_sensitive(true);
                    }
                    rb = rb.header(name, v);
                }
                Ok(rb)
            }
        }
    }

    async fn get_json(&self, url: &str, query: &[(&str, &str)]) -> ProviderResult<Value> {
        let rb = self.request(Method::GET, url, query, None, None)?;
        let resp = errors::send(rb, self.secret()).await?;
        resp.json()
            .await
            .map_err(|e| ProviderError::Decode(errors::redact(&e.to_string(), self.secret())))
    }

    fn model_url(&self, model: &str, op: &str) -> ProviderResult<String> {
        if model.trim().is_empty() {
            return Err(ProviderError::InvalidRequest(
                "Bedrock needs a model id or inference profile id".into(),
            ));
        }
        Ok(format!(
            "{}/model/{}/{op}",
            self.runtime_base,
            encode_path_segment(model)
        ))
    }
}

/// Check that SigV4 credentials are present, without echoing them.
fn sigv4_credentials<'a>(
    access_key_id: &'a str,
    secret_access_key: &'a str,
    session_token: &'a Option<String>,
) -> ProviderResult<sigv4::Credentials<'a>> {
    let access_key_id = access_key_id.trim();
    let secret_access_key = secret_access_key.trim();
    if access_key_id.is_empty() {
        return Err(ProviderError::MissingCredential(
            "AWS access key ID is empty".into(),
        ));
    }
    if secret_access_key.is_empty() {
        return Err(ProviderError::MissingCredential(
            "AWS secret access key is empty".into(),
        ));
    }
    if !access_key_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(ProviderError::MissingCredential(
            "AWS access key ID must be letters and digits only".into(),
        ));
    }
    Ok(sigv4::Credentials {
        access_key_id,
        secret_access_key,
        session_token: session_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty()),
    })
}

/// `https://bedrock-runtime.{region}.amazonaws.com`
pub fn runtime_endpoint(region: &str) -> String {
    format!("https://bedrock-runtime.{region}.amazonaws.com")
}

/// `https://bedrock.{region}.amazonaws.com` (control plane: model discovery).
pub fn control_endpoint(region: &str) -> String {
    format!("https://bedrock.{region}.amazonaws.com")
}

/// AWS region syntax: at least two lowercase words then a number, joined by
/// single hyphens (`us-east-1`, `us-gov-west-1`, `ap-southeast-5`,
/// `us-isob-east-1`, `eusc-de-east-1`). No list of known regions is kept, so
/// new regions work. Anything else could redirect requests to another host or
/// corrupt the SigV4 credential scope.
pub fn validate_region(region: &str) -> ProviderResult<()> {
    let parts: Vec<&str> = region.split('-').collect();
    let ok = match parts.split_last() {
        Some((number, words)) => {
            region.len() <= 63
                && words.len() >= 2
                && words
                    .iter()
                    .all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()))
                && (1..=3).contains(&number.len())
                && number.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    };
    if ok {
        Ok(())
    } else {
        Err(ProviderError::InvalidRequest(format!(
            "not an AWS region name (expected something like us-east-1): {region:?}"
        )))
    }
}

/// Percent-encode a model id or ARN for use as one path segment
/// (`:` and `/` in ARNs must not split the path).
fn encode_path_segment(s: &str) -> String {
    sigv4::uri_encode(s, false)
}

#[async_trait]
impl ModelProvider for BedrockProvider {
    async fn list_models(&self) -> ProviderResult<Vec<ModelInfo>> {
        let foundation = self
            .get_json(&format!("{}/foundation-models", self.control_base), &[])
            .await?;
        // Inference profiles are how many models (for example Anthropic's) are
        // called. A failure here is not fatal: on-demand models still work.
        let mut profiles = Vec::new();
        let mut token: Option<String> = None;
        for _ in 0..MAX_PROFILE_PAGES {
            let mut q = vec![("maxResults", "1000")];
            if let Some(t) = &token {
                q.push(("nextToken", t.as_str()));
            }
            match self
                .get_json(&format!("{}/inference-profiles", self.control_base), &q)
                .await
            {
                Ok(page) => {
                    token = page["nextToken"]
                        .as_str()
                        .filter(|t| !t.is_empty())
                        .map(str::to_string);
                    profiles.push(page);
                    if token.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    tracing::debug!(error = %e, "Bedrock inference profiles unavailable");
                    break;
                }
            }
        }
        Ok(convert::parse_models(&foundation, &profiles))
    }

    async fn chat(&self, req: &ChatRequest) -> ProviderResult<ChatResponse> {
        let body = convert::encode(req)?;
        let rb = self.request(
            Method::POST,
            &self.model_url(&req.model, "converse")?,
            &[],
            Some(&body),
            None,
        )?;
        let resp = errors::send(rb, self.secret()).await?;
        let v: Value = resp
            .json()
            .await
            .map_err(|e| ProviderError::Decode(errors::redact(&e.to_string(), self.secret())))?;
        convert::decode(&v, &req.model)
    }

    async fn chat_stream(&self, req: &ChatRequest) -> ProviderResult<EventStream> {
        let body = convert::encode(req)?;
        let rb = self.request(
            Method::POST,
            &self.model_url(&req.model, "converse-stream")?,
            &[],
            Some(&body),
            Some("application/vnd.amazon.eventstream"),
        )?;
        let resp = errors::send(rb, self.secret()).await?;
        Ok(stream::events(
            Box::pin(resp.bytes_stream()),
            req.model.clone(),
            self.secret().to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_follow_the_region() {
        assert_eq!(
            runtime_endpoint("eu-west-3"),
            "https://bedrock-runtime.eu-west-3.amazonaws.com"
        );
        assert_eq!(
            control_endpoint("us-east-1"),
            "https://bedrock.us-east-1.amazonaws.com"
        );
        let p = BedrockProvider::new(
            reqwest::Client::new(),
            "us-west-2",
            BedrockCredentials::ApiKey("k".into()),
        )
        .unwrap();
        assert_eq!(
            p.model_url("us.anthropic.claude-x-v1:0", "converse")
                .unwrap(),
            "https://bedrock-runtime.us-west-2.amazonaws.com/model/us.anthropic.claude-x-v1%3A0/converse"
        );
    }

    #[test]
    fn rejects_region_names_that_could_change_the_host() {
        for bad in [
            "",
            "US-EAST-1",
            "us-east-1.evil.com",
            "a/b",
            "-x",
            "us-east-1@x",
            "us-east-1-",
            "-us-east-1",
            "us--east-1",
            "us-east",
            "useast1",
            "us-1",
            "us-east-1a",
            "us-east-1000",
            "us-east-1\n",
            "us-east-1/../x",
            "us-east-1 ",
            "us-east-1:443",
        ] {
            assert!(validate_region(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn accepts_region_names_by_syntax_not_by_list() {
        for good in [
            "us-east-1",
            "us-gov-west-1",
            "eu-central-2",
            "ap-southeast-5",
            "cn-north-1",
            "us-iso-east-1",
            "us-isob-east-1",
            "eusc-de-east-1",
            // A region that does not exist yet still has valid syntax.
            "zz-newplace-12",
        ] {
            assert!(validate_region(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn invalid_region_fails_before_any_request() {
        assert!(
            BedrockProvider::new(
                reqwest::Client::new(),
                "us-east-1.evil.com",
                BedrockCredentials::ApiKey("k".into()),
            )
            .is_err()
        );
        let p = BedrockProvider::with_endpoints(
            reqwest::Client::new(),
            "bad region",
            "http://127.0.0.1:9",
            "http://127.0.0.1:9",
            sigv4_creds(None),
        );
        assert_eq!(
            p.request(Method::GET, "http://127.0.0.1:9/x", &[], None, None)
                .unwrap_err()
                .kind(),
            "invalid_request"
        );
    }

    const AKID: &str = "AKIDEXAMPLE";
    const SECRET: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
    const TOKEN: &str = "FwoGZXIvYXdzEXAMPLEsessiontokenvalue==";

    fn sigv4_creds(token: Option<&str>) -> BedrockCredentials {
        BedrockCredentials::SigV4 {
            access_key_id: AKID.into(),
            secret_access_key: SECRET.into(),
            session_token: token.map(str::to_string),
        }
    }

    fn header<'a>(r: &'a reqwest::Request, name: &str) -> &'a str {
        r.headers()
            .get(name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .to_str()
            .unwrap()
    }

    #[test]
    fn sigv4_signs_converse_requests_with_the_bedrock_scope() {
        let p = BedrockProvider::new(
            reqwest::Client::new(),
            "eu-west-3",
            sigv4_creds(Some(TOKEN)),
        )
        .unwrap();
        let body = serde_json::json!({"messages": []});
        let url = p
            .model_url("us.anthropic.claude-x-v1:0", "converse")
            .unwrap();
        let r = p
            .request(Method::POST, &url, &[], Some(&body), None)
            .unwrap()
            .build()
            .unwrap();
        let date = header(&r, "x-amz-date").to_string();
        let body_bytes = serde_json::to_vec(&body).unwrap();
        assert_eq!(r.body().unwrap().as_bytes().unwrap(), &body_bytes[..]);
        assert_eq!(
            header(&r, "x-amz-content-sha256"),
            sha256::hex(&sha256::sha256(&body_bytes))
        );
        assert_eq!(header(&r, "x-amz-security-token"), TOKEN);
        assert!(r.headers()["authorization"].is_sensitive());
        assert!(r.headers()["x-amz-security-token"].is_sensitive());

        // Recompute independently from what was put on the request.
        let expected = sigv4::sign(
            &sigv4::Request {
                method: "POST",
                path: "/model/us.anthropic.claude-x-v1%3A0/converse",
                query: &[],
                headers: &[
                    (
                        "host".into(),
                        "bedrock-runtime.eu-west-3.amazonaws.com".into(),
                    ),
                    ("content-type".into(), "application/json".into()),
                ],
                body: &body_bytes,
            },
            &sigv4::Credentials {
                access_key_id: AKID,
                secret_access_key: SECRET,
                session_token: Some(TOKEN),
            },
            "eu-west-3",
            "bedrock",
            &date,
            true,
        );
        assert!(
            expected
                .canonical_request
                .contains("\n/model/us.anthropic.claude-x-v1%253A0/converse\n"),
            "model id must be double-encoded"
        );
        let auth = header(&r, "authorization");
        assert_eq!(auth, expected.headers.last().unwrap().1);
        assert!(auth.starts_with(&format!(
            "AWS4-HMAC-SHA256 Credential={AKID}/{}/eu-west-3/bedrock/aws4_request, SignedHeaders=content-type;host;x-amz-content-sha256;x-amz-date;x-amz-security-token, Signature=",
            &date[..8]
        )));
        assert!(!auth.contains(SECRET));
        // reqwest's Debug output hides sensitive headers.
        let dbg = format!("{r:?}");
        assert!(!dbg.contains(TOKEN) && !dbg.contains(SECRET), "{dbg}");
    }

    #[test]
    fn sigv4_signs_discovery_queries_and_the_stream_accept_header() {
        let p = BedrockProvider::with_endpoints(
            reqwest::Client::new(),
            "us-east-1",
            "http://127.0.0.1:8123",
            "http://127.0.0.1:8123",
            sigv4_creds(None),
        );
        let r = p
            .request(
                Method::GET,
                "http://127.0.0.1:8123/inference-profiles",
                &[("maxResults", "1000"), ("nextToken", "a/b+c=")],
                None,
                Some("application/json"),
            )
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(
            r.url().as_str(),
            "http://127.0.0.1:8123/inference-profiles?maxResults=1000&nextToken=a%2Fb%2Bc%3D"
        );
        assert!(r.headers().get("x-amz-security-token").is_none());
        let date = header(&r, "x-amz-date").to_string();
        let expected = sigv4::sign(
            &sigv4::Request {
                method: "GET",
                path: "/inference-profiles",
                query: &[
                    ("nextToken".into(), "a/b+c=".into()),
                    ("maxResults".into(), "1000".into()),
                ],
                headers: &[
                    ("host".into(), "127.0.0.1:8123".into()),
                    ("accept".into(), "application/json".into()),
                ],
                body: b"",
            },
            &sigv4::Credentials {
                access_key_id: AKID,
                secret_access_key: SECRET,
                session_token: None,
            },
            "us-east-1",
            "bedrock",
            &date,
            true,
        );
        assert_eq!(
            header(&r, "authorization"),
            expected.headers.last().unwrap().1
        );
        assert!(header(&r, "authorization").contains("SignedHeaders=accept;host;"));
    }

    #[test]
    fn sigv4_rejects_missing_or_malformed_credentials_without_echoing_them() {
        for (id, secret, token) in [
            ("", SECRET, None),
            ("  ", SECRET, None),
            (AKID, "", None),
            ("AKID EXAMPLE", SECRET, None),
            (AKID, SECRET, Some("tok\nen-with-newline")),
        ] {
            let p = BedrockProvider::new(
                reqwest::Client::new(),
                "us-east-1",
                BedrockCredentials::SigV4 {
                    access_key_id: id.into(),
                    secret_access_key: secret.into(),
                    session_token: token.map(str::to_string),
                },
            )
            .unwrap();
            let e = p
                .request(
                    Method::GET,
                    "https://bedrock.us-east-1.amazonaws.com/x",
                    &[],
                    None,
                    None,
                )
                .unwrap_err();
            assert_eq!(e.kind(), "missing_credential", "{id:?}");
            let text = format!("{e} {e:?}");
            assert!(
                !text.contains(SECRET) && !text.contains("tok\nen"),
                "{text}"
            );
        }
        // An empty session token is the same as none.
        let p = BedrockProvider::new(reqwest::Client::new(), "us-east-1", sigv4_creds(Some("  ")))
            .unwrap();
        let r = p
            .request(
                Method::GET,
                "https://bedrock.us-east-1.amazonaws.com/x",
                &[],
                None,
                None,
            )
            .unwrap()
            .build()
            .unwrap();
        assert!(r.headers().get("x-amz-security-token").is_none());
    }

    #[test]
    fn arns_are_one_path_segment() {
        assert_eq!(
            encode_path_segment("arn:aws:bedrock:us-east-1:1:inference-profile/us.x"),
            "arn%3Aaws%3Abedrock%3Aus-east-1%3A1%3Ainference-profile%2Fus.x"
        );
    }

    #[test]
    fn debug_output_hides_credentials() {
        let p = BedrockProvider::new(
            reqwest::Client::new(),
            "us-east-1",
            BedrockCredentials::SigV4 {
                access_key_id: "AKIDEXAMPLE".into(),
                secret_access_key: "wJalrXUtnFEMI".into(),
                session_token: Some("tok".into()),
            },
        )
        .unwrap();
        let s = format!("{p:?}");
        assert!(!s.contains("AKIDEXAMPLE") && !s.contains("wJalr") && !s.contains("tok\""));
    }
}
