//! Minimal Server-Sent Events decoder over a byte stream.

use crate::error::ProviderError;
use bytes::Bytes;
use futures::{Stream, StreamExt};

#[derive(Debug, Clone, PartialEq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental SSE parser. Feed bytes, take complete events.
///
/// Bytes are buffered raw and only complete event blocks are decoded, so a
/// multi-byte UTF-8 character split across network chunks stays intact.
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
}

impl SseParser {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buf.extend_from_slice(chunk);
        if self.buf.contains(&b'\r') {
            // Drop the `\r` of every `\r\n`; a trailing lone `\r` waits for
            // the next chunk.
            let mut out = Vec::with_capacity(self.buf.len());
            let mut i = 0;
            while i < self.buf.len() {
                let b = self.buf[i];
                if !(b == b'\r' && self.buf.get(i + 1) == Some(&b'\n')) {
                    out.push(b);
                }
                i += 1;
            }
            self.buf = out;
        }
        let mut out = Vec::new();
        while let Some(pos) = self.buf.windows(2).position(|w| w == b"\n\n") {
            let raw: Vec<u8> = self.buf.drain(..pos + 2).collect();
            let block = String::from_utf8_lossy(&raw);
            let mut event = None;
            let mut data = Vec::new();
            for line in block.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    event = Some(v.trim().to_string());
                } else if let Some(v) = line.strip_prefix("data:") {
                    data.push(v.strip_prefix(' ').unwrap_or(v).to_string());
                }
            }
            if event.is_some() || !data.is_empty() {
                out.push(SseEvent {
                    event,
                    data: data.join("\n"),
                });
            }
        }
        out
    }
}

pub fn sse_events(
    bytes: impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static,
) -> impl Stream<Item = Result<SseEvent, ProviderError>> + Send + 'static {
    let mut parser = SseParser::default();
    bytes.flat_map(move |chunk| {
        let items: Vec<Result<SseEvent, ProviderError>> = match chunk {
            Ok(b) => parser.push(&b).into_iter().map(Ok).collect(),
            Err(e) => vec![Err(ProviderError::from(e))],
        };
        futures::stream::iter(items)
    })
}

/// A protocol's stream state: turns SSE `data` payloads into events.
pub trait Feed: Send + 'static {
    fn feed(&mut self, data: &str) -> Vec<Result<crate::types::StreamEvent, ProviderError>>;
    /// The provider sent its final event, or an error was already emitted.
    fn finished(&self) -> bool;
    /// Mark the stream finished after a transport error.
    fn fail(&mut self);
}

/// Drive `acc` over an SSE byte stream. A stream that ends without its final
/// event (`[DONE]`, `message_stop`) or an error is a failure, not a silent
/// success (GW-6).
pub fn drive<F: Feed>(
    bytes: impl Stream<Item = Result<Bytes, reqwest::Error>> + Send + 'static,
    acc: F,
) -> crate::provider::EventStream {
    let acc = std::sync::Arc::new(parking_lot::Mutex::new(acc));
    let tail = acc.clone();
    let body = sse_events(bytes)
        .map(move |ev| match ev {
            Err(e) => {
                acc.lock().fail();
                vec![Err(e)]
            }
            Ok(ev) => acc.lock().feed(&ev.data),
        })
        .flat_map(futures::stream::iter);
    let end = futures::stream::once(async move {
        if tail.lock().finished() {
            vec![]
        } else {
            vec![Err(ended_early())]
        }
    })
    .flat_map(futures::stream::iter);
    body.chain(end).boxed()
}

/// The error for a stream that stopped before the provider finished.
pub fn ended_early() -> ProviderError {
    ProviderError::Network("the stream ended before the provider finished the response".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_events_split_across_chunks() {
        let mut p = SseParser::default();
        assert!(p.push(b"event: a\ndata: {\"x\"").is_empty());
        let evs = p.push(b":1}\n\ndata: [DONE]\n\n");
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].event.as_deref(), Some("a"));
        assert_eq!(evs[0].data, "{\"x\":1}");
        assert_eq!(evs[1].data, "[DONE]");
    }

    #[test]
    fn handles_crlf() {
        let mut p = SseParser::default();
        let evs = p.push(b"data: hi\r\n\r\n");
        assert_eq!(
            evs,
            vec![SseEvent {
                event: None,
                data: "hi".into()
            }]
        );
    }

    #[test]
    fn keeps_utf8_split_across_chunks() {
        let text = "data: héllo € 😀\n\n".as_bytes();
        // Split inside every multi-byte character in turn.
        for cut in 1..text.len() {
            let mut p = SseParser::default();
            let mut evs = p.push(&text[..cut]);
            evs.extend(p.push(&text[cut..]));
            assert_eq!(evs.len(), 1, "cut at {cut}");
            assert_eq!(evs[0].data, "héllo € 😀", "cut at {cut}");
        }
    }

    #[test]
    fn handles_crlf_split_across_chunks() {
        let mut p = SseParser::default();
        assert!(p.push(b"data: hi\r").is_empty());
        assert!(p.push(b"\n\r").is_empty());
        let evs = p.push(b"\n");
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].data, "hi");
    }
}
