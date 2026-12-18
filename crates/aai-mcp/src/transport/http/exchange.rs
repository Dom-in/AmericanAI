//! Awaiting a response: JSON or an event stream, with server requests answered.

use super::*;

impl Inner {
    /// Handle one message received while waiting for the response to request `id`.
    pub(super) fn step(
        self: &Arc<Self>,
        message: Value,
        id: u64,
        options: &RequestOptions,
    ) -> Step {
        match jsonrpc::classify(message) {
            Ok(Incoming::Response {
                id: Some(got),
                outcome,
            }) if got == id => Step::Done(outcome.map_err(McpError::Rpc)),
            // An error with no id on our own request's stream can only be about our request.
            Ok(Incoming::Response {
                id: None,
                outcome: Err(rpc),
            }) => Step::Done(Err(McpError::Rpc(rpc))),
            Ok(Incoming::Response { .. }) => {
                self.malformed.fetch_add(1, Ordering::Relaxed);
                self.note("ignored a response for a different request id");
                Step::Continue
            }
            Ok(Incoming::Notification { method, params }) => {
                match route_notification(&method, &params) {
                    Routed::Progress { token, progress } if token == id => {
                        if let Some(sink) = &options.progress {
                            // The caller may have stopped listening; progress is advisory.
                            let _ = sink.send(progress);
                        }
                    }
                    Routed::Event(event) => {
                        // No subscribers is normal.
                        let _ = self.events.send(event);
                    }
                    Routed::Log(line) => self.log.lock().push(&line),
                    Routed::Progress { .. }
                    | Routed::SubscriptionCancelled(_)
                    | Routed::Ignored => {}
                }
                Step::Continue
            }
            Ok(Incoming::Request {
                id: request_id,
                method,
                ..
            }) => {
                self.answer_server_request(request_id, &method);
                Step::Continue
            }
            Err(error) => {
                self.malformed.fetch_add(1, Ordering::Relaxed);
                self.note(&format!("ignored a malformed message: {error}"));
                Step::Continue
            }
        }
    }

    /// Legacy servers may send requests on a stream; answer pings, decline the rest.
    pub(super) fn answer_server_request(self: &Arc<Self>, id: Value, method: &str) {
        if self.era() != Some(Era::Legacy) {
            self.malformed.fetch_add(1, Ordering::Relaxed);
            self.note(&format!(
                "ignored a server-initiated request ({})",
                sanitize_line(method, 80)
            ));
            return;
        }
        let reply = if method == "ping" {
            jsonrpc::result_response(&id, Value::Object(serde_json::Map::new()))
        } else {
            jsonrpc::error_response(&id, -32601, "Method not found")
        };
        let inner = self.clone();
        tokio::spawn(async move {
            match inner.post(&reply, &[]).await {
                Ok(response) if response.status().is_success() => {}
                Ok(response) => inner.note(&format!(
                    "the server rejected our reply to its request (HTTP {})",
                    response.status().as_u16()
                )),
                Err(error) => inner.note(&format!("could not answer a server request: {error}")),
            }
        });
    }

    /// Send a request and read its JSON or SSE response.
    pub(super) async fn exchange(
        self: &Arc<Self>,
        id: u64,
        method: &str,
        body: &Value,
        options: &RequestOptions,
    ) -> McpResult<Value> {
        let response = self.post(body, &options.extra_headers).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(self.status_error(response).await);
        }
        if method == "initialize" {
            let session = response
                .headers()
                .get(SESSION_HEADER)
                .and_then(|v| v.to_str().ok())
                .filter(|s| !s.is_empty() && s.len() <= 1024);
            *self.session_id.write() = session.map(str::to_string);
        }
        if status == StatusCode::ACCEPTED || status == StatusCode::NO_CONTENT {
            return Err(McpError::Protocol(format!(
                "the server acknowledged {method} without answering it"
            )));
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if content_type.starts_with("text/event-stream") {
            let mut stream = response.bytes_stream();
            let mut parser = SseParser::new(self.limits.max_message_bytes);
            let mut events = Vec::new();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(transport_error)?;
                if let Err(error) = parser.feed(&chunk, &mut events) {
                    self.oversized.fetch_add(1, Ordering::Relaxed);
                    return Err(error);
                }
                for event in events.drain(..) {
                    if event.data.trim().is_empty() {
                        continue;
                    }
                    let Ok(message) = serde_json::from_str::<Value>(&event.data) else {
                        self.malformed.fetch_add(1, Ordering::Relaxed);
                        self.note("ignored an SSE event that is not JSON");
                        continue;
                    };
                    if let Step::Done(outcome) = self.step(message, id, options) {
                        return outcome;
                    }
                }
            }
            Err(McpError::Transport(format!(
                "the response stream for {method} ended before the response arrived"
            )))
        } else if content_type.starts_with("application/json") {
            let body = self
                .read_body(response, self.limits.max_message_bytes)
                .await?;
            let parsed: Value = serde_json::from_slice(&body).map_err(|e| {
                McpError::Protocol(format!("the response to {method} is not JSON: {e}"))
            })?;
            // 2025-03-26 allowed a JSON array (batch) as the response body.
            let messages = match parsed {
                Value::Array(items) => items,
                single => vec![single],
            };
            for message in messages {
                if let Step::Done(outcome) = self.step(message, id, options) {
                    return outcome;
                }
            }
            Err(McpError::Protocol(format!(
                "the response body for {method} does not contain the response"
            )))
        } else {
            Err(McpError::Protocol(format!(
                "unexpected content type {:?} in the response to {method}",
                sanitize_line(&content_type, 80)
            )))
        }
    }

    /// Legacy cancellation is an explicit notification; modern cancellation is the closed stream itself.
    pub(super) fn cancel_remote(self: &Arc<Self>, id: u64, reason: &'static str) {
        if self.era() != Some(Era::Legacy) {
            return;
        }
        let inner = self.clone();
        tokio::spawn(async move {
            let message = jsonrpc::notification(
                "notifications/cancelled",
                Some(serde_json::json!({"requestId": id, "reason": reason})),
            );
            if let Err(error) = inner.post(&message, &[]).await {
                tracing::debug!(%error, "could not send a cancellation notification");
            }
        });
    }

    /// Forward change notifications from a long-lived stream until it ends.
    pub(super) async fn pump_events(
        self: &Arc<Self>,
        response: Response,
        own_id: Option<u64>,
    ) -> String {
        let mut stream = response.bytes_stream();
        let mut parser = SseParser::new(self.limits.max_message_bytes);
        let mut events = Vec::new();
        let silent = RequestOptions::with_timeout(Duration::ZERO);
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else {
                return "the notification stream broke".into();
            };
            if parser.feed(&chunk, &mut events).is_err() {
                self.oversized.fetch_add(1, Ordering::Relaxed);
                return "the server sent an oversized event".into();
            }
            for event in events.drain(..) {
                if event.data.trim().is_empty() {
                    continue;
                }
                let Ok(message) = serde_json::from_str::<Value>(&event.data) else {
                    self.malformed.fetch_add(1, Ordering::Relaxed);
                    continue;
                };
                // A response to the listen request itself is the server's graceful close.
                if let Step::Done(outcome) = self.step(message, own_id.unwrap_or(u64::MAX), &silent)
                {
                    return match outcome {
                        Ok(_) => "the server ended the subscription".into(),
                        Err(error) => format!("the server refused the subscription: {error}"),
                    };
                }
            }
        }
        "the notification stream closed".into()
    }
}
