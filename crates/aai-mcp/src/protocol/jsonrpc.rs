//! JSON-RPC 2.0 framing.

use crate::error::RpcError;
use serde_json::{Value, json};

/// A message received from a server, classified by shape.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// Answer to one of our requests. `id` is `None` when the server could not
    /// tell which request it was answering (error with a null or missing id).
    Response {
        id: Option<u64>,
        outcome: Result<Value, RpcError>,
    },
    /// A request from the server (legacy revisions only).
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
}

pub fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

pub fn notification(method: &str, params: Option<Value>) -> Value {
    match params {
        Some(params) => json!({"jsonrpc": "2.0", "method": method, "params": params}),
        None => json!({"jsonrpc": "2.0", "method": method}),
    }
}

pub fn result_response(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

pub fn error_response(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Our request ids are unsigned integers; anything else cannot be ours.
fn our_id(id: &Value) -> Option<u64> {
    id.as_u64()
}

/// Classify a parsed message. `Err` describes why it is not valid JSON-RPC;
/// the caller logs it and carries on.
pub fn classify(message: Value) -> Result<Incoming, String> {
    let Value::Object(mut map) = message else {
        return Err("message is not a JSON object".into());
    };
    let id = map.remove("id");
    let method = map.remove("method");
    match method {
        Some(Value::String(method)) => {
            let params = map.remove("params").unwrap_or(Value::Null);
            match id {
                Some(Value::Null) | None => Ok(Incoming::Notification { method, params }),
                Some(id @ (Value::String(_) | Value::Number(_))) => {
                    Ok(Incoming::Request { id, method, params })
                }
                Some(_) => Err("request id is neither a string nor a number".into()),
            }
        }
        Some(_) => Err("method is not a string".into()),
        None => {
            let id = id.as_ref().and_then(our_id);
            if let Some(error) = map.remove("error") {
                let code = error
                    .get("code")
                    .and_then(Value::as_i64)
                    .ok_or("error without an integer code")?;
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let data = error.get("data").cloned();
                Ok(Incoming::Response {
                    id,
                    outcome: Err(RpcError {
                        code,
                        message,
                        data,
                    }),
                })
            } else if let Some(result) = map.remove("result") {
                Ok(Incoming::Response {
                    id,
                    outcome: Ok(result),
                })
            } else {
                Err("message has neither method, result nor error".into())
            }
        }
    }
}

/// Best-effort recovery of the request id from a message too large to parse.
///
/// Servers put `"id"` either near the start or at the very end of a response,
/// so the retained head and tail of the line are searched for `"id":<digits>`.
/// The caller only uses the answer to fail a request that is actually pending.
pub fn find_id_in_fragments(head: &[u8], tail: &[u8]) -> Option<u64> {
    fn scan(fragment: &[u8], last: bool) -> Option<u64> {
        const KEY: &[u8] = b"\"id\"";
        let mut found = None;
        let mut i = 0;
        while i + KEY.len() <= fragment.len() {
            if &fragment[i..i + KEY.len()] == KEY {
                let mut j = i + KEY.len();
                while j < fragment.len() && fragment[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < fragment.len() && fragment[j] == b':' {
                    j += 1;
                    while j < fragment.len() && fragment[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    let start = j;
                    while j < fragment.len() && fragment[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j > start
                        && j - start <= 19
                        && let Some(id) = std::str::from_utf8(&fragment[start..j])
                            .ok()
                            .and_then(|s| s.parse().ok())
                    {
                        found = Some(id);
                        if !last {
                            return found;
                        }
                    }
                }
            }
            i += 1;
        }
        found
    }
    scan(tail, true).or_else(|| scan(head, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_classified_by_shape() {
        assert_eq!(
            classify(json!({"jsonrpc": "2.0", "id": 3, "result": {"ok": true}})).unwrap(),
            Incoming::Response {
                id: Some(3),
                outcome: Ok(json!({"ok": true}))
            }
        );
        assert!(matches!(
            classify(
                json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -32601, "message": "nope"}})
            )
            .unwrap(),
            Incoming::Response {
                id: Some(4),
                outcome: Err(RpcError { code: -32601, .. })
            }
        ));
        assert_eq!(
            classify(json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progress": 1}})).unwrap(),
            Incoming::Notification { method: "notifications/progress".into(), params: json!({"progress": 1}) }
        );
        assert!(matches!(
            classify(json!({"jsonrpc": "2.0", "id": "srv-1", "method": "ping"})).unwrap(),
            Incoming::Request { .. }
        ));
        // A response to an id we could never have issued is still a response, just unroutable.
        assert!(matches!(
            classify(json!({"id": "abc", "result": {}})).unwrap(),
            Incoming::Response { id: None, .. }
        ));
    }

    #[test]
    fn garbage_is_rejected_not_panicked_on() {
        for bad in [
            json!(null),
            json!([1, 2]),
            json!("text"),
            json!({}),
            json!({"id": 1}),
            json!({"method": 5}),
            json!({"id": 1, "error": "x"}),
        ] {
            assert!(classify(bad).is_err());
        }
    }

    #[test]
    fn ids_are_recovered_from_oversized_fragments() {
        assert_eq!(
            find_id_in_fragments(
                br#"{"jsonrpc":"2.0","id":17,"result":{"content":[{"text":"aaaa"#,
                b"aaaa\"}]}}"
            ),
            Some(17)
        );
        assert_eq!(
            find_id_in_fragments(
                br#"{"result":{"content":[{"text":"aa"#,
                br#"aa"}]},"jsonrpc":"2.0","id": 42}"#
            ),
            Some(42)
        );
        assert_eq!(
            find_id_in_fragments(b"{\"result\":\"aaaa", b"aaaa\"}"),
            None
        );
        assert_eq!(find_id_in_fragments(br#"{"id":"str","x":1"#, b""), None);
    }
}
