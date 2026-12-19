//! Handling incoming lines and writing outgoing messages.

use super::*;

impl Shared {
    pub(super) async fn handle_line(&self, bytes: &[u8]) {
        let trimmed = bytes.trim_ascii();
        if trimmed.is_empty() {
            return;
        }
        let message = match serde_json::from_slice::<Value>(trimmed)
            .map_err(|e| e.to_string())
            .and_then(jsonrpc::classify)
        {
            Ok(message) => message,
            Err(error) => {
                self.malformed.fetch_add(1, Ordering::Relaxed);
                let snippet: String = String::from_utf8_lossy(trimmed).chars().take(120).collect();
                self.note(&format!("ignored a malformed message ({error}): {snippet}"));
                return;
            }
        };
        match message {
            Incoming::Response {
                id: Some(id),
                outcome,
            } => {
                let pending = self.pending.lock().remove(&id);
                if let Some(pending) = pending {
                    // The caller may have gone away (timeout, cancellation); that is fine.
                    let _ = pending.reply.send(outcome.map_err(McpError::Rpc));
                } else if self.subscriptions.lock().remove(&id) {
                    let reason = match outcome {
                        Ok(_) => "the server ended the subscription".to_string(),
                        Err(error) => format!(
                            "the server refused the subscription: {} ({})",
                            crate::sanitize::sanitize_line(&error.message, 200),
                            error.code
                        ),
                    };
                    // No subscribers is normal.
                    let _ = self.events.send(ServerEvent::SubscriptionEnded { reason });
                }
                // Otherwise: a late answer to a request we stopped waiting for.
            }
            Incoming::Response { id: None, .. } => {
                self.malformed.fetch_add(1, Ordering::Relaxed);
                self.note("ignored a response that does not match any request id");
            }
            Incoming::Notification { method, params } => match route_notification(&method, &params)
            {
                Routed::Progress { token, progress } => {
                    if let Some(sink) = self
                        .pending
                        .lock()
                        .get(&token)
                        .and_then(|p| p.progress.clone())
                    {
                        // The caller may have stopped listening; progress is advisory.
                        let _ = sink.send(progress);
                    }
                }
                Routed::Event(event) => {
                    // No subscribers is normal.
                    let _ = self.events.send(event);
                }
                Routed::SubscriptionCancelled(id) => {
                    if self.subscriptions.lock().remove(&id) {
                        // No subscribers is normal.
                        let _ = self.events.send(ServerEvent::SubscriptionEnded {
                            reason: "the server cancelled the subscription".into(),
                        });
                    }
                }
                Routed::Log(line) => self.log.lock().push(&line),
                Routed::Ignored => {}
            },
            Incoming::Request { id, method, .. } => {
                if !self.legacy.load(Ordering::Relaxed) {
                    // Modern servers must not send requests, and a client must not send responses.
                    self.malformed.fetch_add(1, Ordering::Relaxed);
                    self.note(&format!(
                        "ignored a server-initiated request ({})",
                        crate::sanitize::sanitize_line(&method, 80)
                    ));
                    return;
                }
                let reply = if method == "ping" {
                    jsonrpc::result_response(&id, Value::Object(serde_json::Map::new()))
                } else {
                    // Sampling, roots and elicitation are not offered by this client.
                    jsonrpc::error_response(&id, -32601, "Method not found")
                };
                if let Err(error) = self.write(&reply).await {
                    self.note(&format!("could not answer a server request: {error}"));
                }
            }
        }
    }

    pub(super) fn handle_oversized(&self, head: &[u8], tail: &[u8], total: usize) {
        self.oversized.fetch_add(1, Ordering::Relaxed);
        self.note(&format!(
            "discarded a {total} byte message (limit {})",
            self.limits.max_message_bytes
        ));
        // Fail the request it most likely answered, rather than letting it time out.
        if let Some(id) = jsonrpc::find_id_in_fragments(head, tail)
            && let Some(pending) = self.pending.lock().remove(&id)
        {
            // The caller may have gone away (timeout, cancellation); that is fine.
            let _ = pending.reply.send(Err(McpError::MessageTooLarge {
                limit: self.limits.max_message_bytes,
            }));
        }
    }

    pub(super) async fn write(&self, message: &Value) -> McpResult<()> {
        let mut text = message.to_string();
        if text.len() > self.limits.max_message_bytes {
            return Err(McpError::MessageTooLarge {
                limit: self.limits.max_message_bytes,
            });
        }
        text.push('\n');
        let mut writer = self.writer.lock().await;
        let Some(stdin) = writer.as_mut() else {
            return Err(McpError::ConnectionClosed(self.closed_reason()));
        };
        let outcome = async {
            stdin.write_all(text.as_bytes()).await?;
            stdin.flush().await
        }
        .await;
        if let Err(error) = outcome {
            *writer = None;
            drop(writer);
            self.drain_stderr().await;
            self.mark_closed(&format!("writing to the server failed: {error}"));
            return Err(McpError::ConnectionClosed(self.closed_reason()));
        }
        Ok(())
    }

    pub(super) fn closed_reason(&self) -> String {
        self.closed
            .lock()
            .clone()
            .unwrap_or_else(|| "connection closed".into())
    }

    /// Record the end of the connection and fail everything still waiting.
    pub(super) fn mark_closed(&self, reason: &str) {
        {
            let mut closed = self.closed.lock();
            if closed.is_some() {
                return;
            }
            *closed = Some(reason.to_string());
        }
        let waiting: Vec<Pending> = self.pending.lock().drain().map(|(_, p)| p).collect();
        for pending in waiting {
            // A caller that already gave up has nothing to be told.
            let _ = pending
                .reply
                .send(Err(McpError::ConnectionClosed(reason.to_string())));
        }
        self.subscriptions.lock().clear();
        // No subscribers is normal.
        let _ = self.events.send(ServerEvent::Closed {
            reason: reason.to_string(),
        });
    }

    pub(super) fn cancelled_notification(id: u64, reason: &str) -> Value {
        jsonrpc::notification(
            "notifications/cancelled",
            Some(serde_json::json!({"requestId": id, "reason": reason})),
        )
    }
}
