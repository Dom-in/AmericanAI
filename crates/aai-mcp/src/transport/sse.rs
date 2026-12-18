//! Incremental parser for Server-Sent Events streams.
//!
//! Only what MCP uses is kept: the `data` of each event (one JSON-RPC message)
//! and its `event` name. Comments (keep-alives), ids and retry hints are
//! ignored. The amount of data buffered for one event is capped.

use crate::error::{McpError, McpResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

pub struct SseParser {
    line: Vec<u8>,
    data: String,
    has_data: bool,
    event: Option<String>,
    skip_lf: bool,
    max_event_bytes: usize,
}

impl SseParser {
    pub fn new(max_event_bytes: usize) -> Self {
        Self {
            line: Vec::new(),
            data: String::new(),
            has_data: false,
            event: None,
            skip_lf: false,
            max_event_bytes,
        }
    }

    /// Consume a chunk of the stream, appending completed events to `out`.
    pub fn feed(&mut self, chunk: &[u8], out: &mut Vec<SseEvent>) -> McpResult<()> {
        for &byte in chunk {
            match byte {
                b'\r' => {
                    self.skip_lf = true;
                    self.end_line(out)?;
                }
                b'\n' => {
                    if self.skip_lf {
                        self.skip_lf = false;
                    } else {
                        self.end_line(out)?;
                    }
                }
                other => {
                    self.skip_lf = false;
                    self.line.push(other);
                    if self.line.len() + self.data.len() > self.max_event_bytes {
                        return Err(McpError::MessageTooLarge {
                            limit: self.max_event_bytes,
                        });
                    }
                }
            }
        }
        Ok(())
    }

    /// Finish one line. The cap is checked again after decoding: the raw-byte
    /// check in [`Self::feed`] alone is not enough, because each invalid UTF-8
    /// byte decodes to U+FFFD, which takes three bytes.
    fn end_line(&mut self, out: &mut Vec<SseEvent>) -> McpResult<()> {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            if self.has_data {
                let mut data = std::mem::take(&mut self.data);
                if data.ends_with('\n') {
                    data.pop();
                }
                out.push(SseEvent {
                    event: self.event.take(),
                    data,
                });
            }
            self.data.clear();
            self.has_data = false;
            self.event = None;
            return Ok(());
        }
        if line[0] == b':' {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&line);
        let (field, value) = match text.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (text.as_ref(), ""),
        };
        match field {
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
                self.has_data = true;
                // The trailing newline is removed when the event completes.
                if self.data.len() - 1 > self.max_event_bytes {
                    return Err(self.too_large());
                }
            }
            "event" => {
                if value.len() > self.max_event_bytes {
                    return Err(self.too_large());
                }
                self.event = Some(value.to_string());
            }
            _ => {}
        }
        Ok(())
    }

    /// Drop the event being assembled and report it as too large.
    fn too_large(&mut self) -> McpError {
        self.data.clear();
        self.has_data = false;
        self.event = None;
        McpError::MessageTooLarge {
            limit: self.max_event_bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(chunks: &[&[u8]]) -> Vec<SseEvent> {
        let mut parser = SseParser::new(1024);
        let mut out = Vec::new();
        for chunk in chunks {
            parser.feed(chunk, &mut out).unwrap();
        }
        out
    }

    #[test]
    fn events_are_assembled_across_chunks_and_line_endings() {
        let events = parse(&[
            b"event: message\r\ndata: {\"a\":",
            b"1}\r\n\r\n: keep-alive\n\ndata: x\ndata: y\n\n",
            b"id: 5\rdata:z\r\r",
        ]);
        assert_eq!(
            events,
            vec![
                SseEvent {
                    event: Some("message".into()),
                    data: "{\"a\":1}".into()
                },
                SseEvent {
                    event: None,
                    data: "x\ny".into()
                },
                SseEvent {
                    event: None,
                    data: "z".into()
                },
            ]
        );
    }

    #[test]
    fn an_event_without_data_is_not_dispatched() {
        assert!(parse(&[b"event: ping\n\nid: 1\n\n"]).is_empty());
    }

    #[test]
    fn oversized_events_are_refused() {
        let mut parser = SseParser::new(64);
        let mut out = Vec::new();
        let error = parser
            .feed(
                format!("data: {}\n\n", "x".repeat(500)).as_bytes(),
                &mut out,
            )
            .unwrap_err();
        assert!(matches!(error, McpError::MessageTooLarge { limit: 64 }));
    }

    #[test]
    fn invalid_utf8_cannot_grow_an_event_past_the_cap() {
        // 10 invalid bytes pass the raw check (15 bytes with "data:") but
        // decode to 30 bytes of U+FFFD.
        let max = 15;
        let mut bytes = b"data:".to_vec();
        bytes.extend([0x80; 10]);
        bytes.extend(b"\n\n");
        let mut parser = SseParser::new(max);
        let mut out = Vec::new();
        let result = parser.feed(&bytes, &mut out);
        assert!(
            matches!(result, Err(McpError::MessageTooLarge { limit: 15 })),
            "{result:?}"
        );
        assert!(out.is_empty(), "{out:?}");

        // Within the cap after decoding, the event is delivered.
        let mut parser = SseParser::new(max);
        let mut bytes = b"data:".to_vec();
        bytes.extend([0x80; 4]);
        bytes.extend(b"\n\n");
        parser.feed(&bytes, &mut out).unwrap();
        assert_eq!(out.len(), 1);
        assert!(out[0].data.len() <= max);
    }
}
