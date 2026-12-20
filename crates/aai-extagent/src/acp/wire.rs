//! JSON-RPC messages, one per line, with a bounded reader.

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

/// Longest message accepted from the agent.
pub(super) const MAX_MESSAGE: usize = 8 * 1024 * 1024;

pub(super) const METHOD_NOT_FOUND: i64 = -32601;
pub(super) const INVALID_PARAMS: i64 = -32602;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RpcError {
    pub code: i64,
    pub message: String,
}

/// One message from the agent. Everything in it is untrusted.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Incoming {
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
    Response {
        id: Value,
        result: Result<Value, RpcError>,
    },
}

/// Read one line as a JSON-RPC message; `None` when it is not one.
pub(crate) fn parse_line(line: &str) -> Option<Incoming> {
    let Ok(Value::Object(mut m)) = serde_json::from_str::<Value>(line.trim()) else {
        return None;
    };
    let id = m.remove("id");
    if let Some(method) = m.get("method") {
        let method = method.as_str()?.to_string();
        let params = m.remove("params").unwrap_or(Value::Null);
        return Some(match id {
            Some(id @ (Value::String(_) | Value::Number(_))) => {
                Incoming::Request { id, method, params }
            }
            Some(_) => return None,
            None => Incoming::Notification { method, params },
        });
    }
    let id = id?;
    if let Some(e) = m.get("error").filter(|e| !e.is_null()) {
        return Some(Incoming::Response {
            id,
            result: Err(RpcError {
                code: e.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: e
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("no message")
                    .to_string(),
            }),
        });
    }
    let result = m.remove("result")?;
    Some(Incoming::Response {
        id,
        result: Ok(result),
    })
}

pub(super) fn request(id: u64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

pub(super) fn ok(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub(super) fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Line {
    Text(String),
    /// Longer than [`MAX_MESSAGE`]; nothing after it can be trusted to line up.
    TooLong,
    Eof,
}

/// Reads lines without ever holding more than [`MAX_MESSAGE`] bytes.
pub(super) struct LineReader<R> {
    reader: BufReader<R>,
    partial: Vec<u8>,
    max: usize,
}

impl<R: AsyncRead + Unpin> LineReader<R> {
    pub(super) fn new(reader: R, max: usize) -> Self {
        Self {
            reader: BufReader::with_capacity(16 * 1024, reader),
            partial: Vec::new(),
            max,
        }
    }

    /// The next line. Cancel-safe: what was read stays in `self`, so it can
    /// be used as a `select!` branch.
    pub(super) async fn next(&mut self) -> std::io::Result<Line> {
        loop {
            let chunk = self.reader.fill_buf().await?;
            if chunk.is_empty() {
                return Ok(if self.partial.is_empty() {
                    Line::Eof
                } else {
                    Line::Text(take_text(&mut self.partial))
                });
            }
            let end = chunk.iter().position(|b| *b == b'\n');
            let body = &chunk[..end.unwrap_or(chunk.len())];
            let too_long = self.partial.len() + body.len() > self.max;
            if !too_long {
                self.partial.extend_from_slice(body);
            }
            let used = end.map_or(chunk.len(), |i| i + 1);
            self.reader.consume(used);
            if too_long {
                self.partial.clear();
                return Ok(Line::TooLong);
            }
            if end.is_some() {
                return Ok(Line::Text(take_text(&mut self.partial)));
            }
        }
    }
}

fn take_text(bytes: &mut Vec<u8>) -> String {
    String::from_utf8_lossy(&std::mem::take(bytes)).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_notifications_and_responses_are_told_apart() {
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","id":5,"method":"x","params":{}}"#),
            Some(Incoming::Request { .. })
        ));
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","method":"x"}"#),
            Some(Incoming::Notification { .. })
        ));
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","id":2,"result":{}}"#),
            Some(Incoming::Response { result: Ok(_), .. })
        ));
        let Some(Incoming::Response { result: Err(e), .. }) =
            parse_line(r#"{"id":1,"error":{"code":-32000,"message":"sign in"}}"#)
        else {
            panic!("expected an error response");
        };
        assert_eq!((e.code, e.message.as_str()), (-32000, "sign in"));
        for junk in [
            "",
            "hello",
            "[]",
            "{}",
            r#"{"id":{},"method":"x"}"#,
            r#"{"method":3}"#,
        ] {
            assert_eq!(parse_line(junk), None, "{junk:?}");
        }
    }

    #[tokio::test]
    async fn lines_are_split_and_bounded() {
        let mut r = LineReader::new(&b"one\ntwo\n\nlast"[..], 10);
        for want in ["one", "two", "", "last"] {
            assert_eq!(r.next().await.unwrap(), Line::Text(want.into()));
        }
        assert_eq!(r.next().await.unwrap(), Line::Eof);

        let long = vec![b'x'; 40_000];
        let mut r = LineReader::new(&long[..], 20_000);
        assert_eq!(r.next().await.unwrap(), Line::TooLong);
    }
}
