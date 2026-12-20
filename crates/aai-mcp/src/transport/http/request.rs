//! POSTing messages and reading HTTP responses.

use super::*;

impl Inner {
    pub(super) fn note(&self, text: &str) {
        self.log.lock().push(&format!("[client] {text}"));
    }

    pub(super) fn era(&self) -> Option<Era> {
        self.protocol.read().era
    }

    /// Headers for a POST carrying `body`.
    pub(super) fn post_headers(&self, body: &Value, extra: &[(String, String)]) -> HeaderMap {
        let mut headers = self.base_headers.clone();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/event-stream"),
        );
        let protocol = self.protocol.read().clone();
        if let Some((name, value)) = protocol
            .version
            .as_deref()
            .and_then(|v| header(VERSION_HEADER, v))
        {
            headers.insert(name, value);
        }
        if let Some((name, value)) = self
            .session_id
            .read()
            .as_deref()
            .and_then(|s| header(SESSION_HEADER, s))
        {
            headers.insert(name, value);
        }
        if protocol.era == Some(Era::Modern) {
            if let Some((name, value)) = body
                .get("method")
                .and_then(Value::as_str)
                .and_then(|m| header("mcp-method", m))
            {
                headers.insert(name, value);
            }
            let target = body
                .get("params")
                .and_then(|p| p.get("name").or_else(|| p.get("uri")))
                .and_then(Value::as_str);
            if let Some((name, value)) =
                target.and_then(|t| header("mcp-name", &encode_header_value(t)))
            {
                headers.insert(name, value);
            }
            for (name, value) in extra {
                if let (Ok(name), Ok(value)) = (
                    HeaderName::from_bytes(name.as_bytes()),
                    HeaderValue::from_str(value),
                ) {
                    headers.insert(name, value);
                }
            }
        }
        headers
    }

    pub(super) async fn post(
        &self,
        body: &Value,
        extra: &[(String, String)],
    ) -> McpResult<Response> {
        let text = body.to_string();
        if text.len() > self.limits.max_message_bytes {
            return Err(McpError::MessageTooLarge {
                limit: self.limits.max_message_bytes,
            });
        }
        self.send(Method::POST, self.post_headers(body, extra), Some(text))
            .await
    }

    /// Send one request, authorised if the owner signed in to this server. A
    /// token refused with 401 is renewed and the request sent once more: the
    /// server has not acted on it.
    pub(super) async fn send(
        &self,
        method: Method,
        headers: HeaderMap,
        body: Option<String>,
    ) -> McpResult<Response> {
        let Some(source) = self.bearer.get() else {
            return self.send_with(method, headers, body, None).await;
        };
        let token = source.token(None).await?;
        let mut response = self
            .send_with(method.clone(), headers.clone(), body.clone(), Some(&token))
            .await?;
        if response.status() == StatusCode::UNAUTHORIZED {
            let token = source.token(Some(&token)).await?;
            response = self.send_with(method, headers, body, Some(&token)).await?;
        }
        if response.status() == StatusCode::FORBIDDEN {
            let challenge = Challenge::from_headers(response.headers());
            if challenge.asks_for_more_scope() {
                source.more_scopes_needed(challenge.scopes).await;
            }
        }
        Ok(response)
    }

    async fn send_with(
        &self,
        method: Method,
        mut headers: HeaderMap,
        body: Option<String>,
        token: Option<&str>,
    ) -> McpResult<Response> {
        if let Some(token) = token {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|_| McpError::SignIn("the token is not valid".into()))?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        let mut request = self
            .client
            .request(method, self.url.clone())
            .headers(headers);
        if let Some(body) = body {
            request = request.body(body);
        }
        request.send().await.map_err(transport_error)
    }

    /// Read a whole body, refusing to buffer more than `limit` bytes.
    pub(super) async fn read_body(&self, response: Response, limit: usize) -> McpResult<Vec<u8>> {
        let mut stream = response.bytes_stream();
        let mut body = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(transport_error)?;
            if body.len() + chunk.len() > limit {
                self.oversized.fetch_add(1, Ordering::Relaxed);
                return Err(McpError::MessageTooLarge { limit });
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// Turn a non-success status into an error, keeping a JSON-RPC error body if there is one.
    pub(super) async fn status_error(&self, response: Response) -> McpError {
        let status = response.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return McpError::Auth {
                status: status.as_u16(),
            };
        }
        if status == StatusCode::NOT_FOUND && self.session_id.read().is_some() {
            return McpError::SessionExpired;
        }
        let body = match self.read_body(response, ERROR_BODY_LIMIT).await {
            Ok(body) => body,
            Err(_) => {
                return McpError::Http {
                    status: status.as_u16(),
                    detail: "response body unreadable or too large".into(),
                };
            }
        };
        if let Ok(Incoming::Response {
            outcome: Err(rpc), ..
        }) = serde_json::from_slice::<Value>(&body)
            .map_err(|e| e.to_string())
            .and_then(jsonrpc::classify)
        {
            return McpError::Rpc(rpc);
        }
        McpError::Http {
            status: status.as_u16(),
            detail: sanitize_line(&String::from_utf8_lossy(&body), 300),
        }
    }
}
