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
    /// A `\r` was the last byte seen: it ends a line, but whether a `\n`
    /// follows (one `\r\n` terminator) is only known from the next byte.
    pending_cr: bool,
}

impl SseParser {
    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        // `\r\n`, `\n` and a lone `\r` all end a line. Normalise them to
        // `\n` byte by byte, carrying a trailing `\r` into the next chunk, so
        // the result never depends on where the network split the stream.
        self.buf.reserve(chunk.len());
        for &b in chunk {
            if std::mem::take(&mut self.pending_cr) {
                self.buf.push(b'\n');
                if b == b'\n' {
                    continue;
                }
            }
            if b == b'\r' {
                self.pending_cr = true;
            } else {
                self.buf.push(b);
            }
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
    fn lone_cr_line_ends_give_the_same_events_however_split() {
        // Found by the aai-proptests split-invariance property on CI.
        let stream = b"data:\nid: 1data: id: 1data: retry: 10\n\r\r\ndata: x\r\rdata: y\r";
        let whole = SseParser::default().push(stream);
        assert_eq!(whole.len(), 2, "{whole:?}");
        for cut in 0..=stream.len() {
            let mut p = SseParser::default();
            let mut got = p.push(&stream[..cut]);
            got.extend(p.push(&stream[cut..]));
            assert_eq!(got, whole, "cut at {cut}");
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
