//! AWS event-stream binary framing (`application/vnd.amazon.eventstream`),
//! the wire encoding of Bedrock `ConverseStream` responses.
//!
//! One message on the wire:
//!
//! ```text
//! total_len: u32 BE | headers_len: u32 BE | prelude_crc: u32 BE   (12-byte prelude)
//! headers (headers_len bytes) | payload | message_crc: u32 BE
//! ```
//!
//! `prelude_crc` is the CRC-32 (IEEE) of the first 8 bytes; `message_crc`
//! covers everything before it. The decoder is bounded: it never buffers more
//! than one declared message, and refuses messages over [`MAX_MESSAGE_LEN`].

use crate::error::ProviderError;

/// AWS caps a single event-stream message at 16 MiB.
pub const MAX_MESSAGE_LEN: usize = 16 * 1024 * 1024;
/// AWS caps the header section at 128 KiB.
pub const MAX_HEADERS_LEN: usize = 128 * 1024;
const PRELUDE_LEN: usize = 12;
const MIN_MESSAGE_LEN: usize = PRELUDE_LEN + 4;

/// A typed header value (type ids 0-9 of the event-stream spec).
#[derive(Debug, Clone, PartialEq)]
pub enum HeaderValue {
    Bool(bool),
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Bytes(Vec<u8>),
    String(String),
    Timestamp(i64),
    Uuid([u8; 16]),
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventMessage {
    pub headers: Vec<(String, HeaderValue)>,
    pub payload: Vec<u8>,
}

impl EventMessage {
    /// A string header's value, if present and of string type.
    pub fn header_str(&self, name: &str) -> Option<&str> {
        self.headers.iter().find_map(|(n, v)| match v {
            HeaderValue::String(s) if n == name => Some(s.as_str()),
            _ => None,
        })
    }
}

/// Incremental decoder. Feed arbitrary byte chunks, take complete messages.
/// After a framing error the decoder stays failed: the stream cannot be
/// resynchronised, so callers must end it.
#[derive(Default)]
pub struct EventStreamDecoder {
    buf: Vec<u8>,
    failed: bool,
}

impl EventStreamDecoder {
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<EventMessage>, ProviderError> {
        if self.failed {
            return Err(frame_err("decoder already failed"));
        }
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        loop {
            if self.buf.len() < PRELUDE_LEN {
                break;
            }
            let total = match check_prelude(&self.buf[..PRELUDE_LEN]) {
                Ok((total, _)) => total,
                Err(e) => {
                    self.fail();
                    return Err(e);
                }
            };
            if self.buf.len() < total {
                // Reserve at most what the (validated, bounded) message needs.
                self.buf.reserve(total - self.buf.len());
                break;
            }
            match parse_message(&self.buf[..total]) {
                Ok(m) => out.push(m),
                Err(e) => {
                    self.fail();
                    return Err(e);
                }
            }
            self.buf.drain(..total);
        }
        Ok(out)
    }

    /// True when no partial message is buffered.
    pub fn is_idle(&self) -> bool {
        self.buf.is_empty()
    }

    fn fail(&mut self) {
        self.failed = true;
        self.buf = Vec::new();
    }
}

fn frame_err(what: &str) -> ProviderError {
    ProviderError::Decode(format!("event-stream: {what}"))
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// Validate the 12-byte prelude; returns (total_len, headers_len).
fn check_prelude(p: &[u8]) -> Result<(usize, usize), ProviderError> {
    if crc32(&p[..8]) != be32(&p[8..12]) {
        return Err(frame_err("prelude checksum mismatch"));
    }
    let total = be32(&p[0..4]) as usize;
    let headers = be32(&p[4..8]) as usize;
    if !(MIN_MESSAGE_LEN..=MAX_MESSAGE_LEN).contains(&total) {
        return Err(frame_err("message length out of range"));
    }
    if headers > MAX_HEADERS_LEN || headers > total - MIN_MESSAGE_LEN {
        return Err(frame_err("header length out of range"));
    }
    Ok((total, headers))
}

/// Parse one complete message (exactly `total_len` bytes).
pub fn parse_message(b: &[u8]) -> Result<EventMessage, ProviderError> {
    if b.len() < MIN_MESSAGE_LEN {
        return Err(frame_err("message truncated"));
    }
    let (total, hlen) = check_prelude(&b[..PRELUDE_LEN])?;
    if b.len() != total {
        return Err(frame_err("message length mismatch"));
    }
    if crc32(&b[..total - 4]) != be32(&b[total - 4..]) {
        return Err(frame_err("message checksum mismatch"));
    }
    let headers = parse_headers(&b[PRELUDE_LEN..PRELUDE_LEN + hlen])?;
    Ok(EventMessage {
        headers,
        payload: b[PRELUDE_LEN + hlen..total - 4].to_vec(),
    })
}

fn parse_headers(mut h: &[u8]) -> Result<Vec<(String, HeaderValue)>, ProviderError> {
    fn take<'a>(h: &mut &'a [u8], n: usize) -> Result<&'a [u8], ProviderError> {
        if h.len() < n {
            return Err(frame_err("header truncated"));
        }
        let (a, rest) = h.split_at(n);
        *h = rest;
        Ok(a)
    }
    fn fixed<const N: usize>(h: &mut &[u8]) -> Result<[u8; N], ProviderError> {
        let mut a = [0u8; N];
        a.copy_from_slice(take(h, N)?);
        Ok(a)
    }
    let mut out = Vec::new();
    while !h.is_empty() {
        let name_len = take(&mut h, 1)?[0] as usize;
        let name = std::str::from_utf8(take(&mut h, name_len)?)
            .map_err(|_| frame_err("header name is not UTF-8"))?
            .to_string();
        let value = match take(&mut h, 1)?[0] {
            0 => HeaderValue::Bool(true),
            1 => HeaderValue::Bool(false),
            2 => HeaderValue::Byte(i8::from_be_bytes(fixed(&mut h)?)),
            3 => HeaderValue::Short(i16::from_be_bytes(fixed(&mut h)?)),
            4 => HeaderValue::Int(i32::from_be_bytes(fixed(&mut h)?)),
            5 => HeaderValue::Long(i64::from_be_bytes(fixed(&mut h)?)),
            6 => {
                let len = u16::from_be_bytes(fixed(&mut h)?) as usize;
                HeaderValue::Bytes(take(&mut h, len)?.to_vec())
            }
            7 => {
                let len = u16::from_be_bytes(fixed(&mut h)?) as usize;
                let raw = take(&mut h, len)?;
                HeaderValue::String(
                    std::str::from_utf8(raw)
                        .map_err(|_| frame_err("string header is not UTF-8"))?
                        .to_string(),
                )
            }
            8 => HeaderValue::Timestamp(i64::from_be_bytes(fixed(&mut h)?)),
            9 => HeaderValue::Uuid(fixed(&mut h)?),
            t => return Err(frame_err(&format!("unknown header type {t}"))),
        };
        out.push((name, value));
    }
    Ok(out)
}

/// Encode one message. Used by tests and loopback stand-in servers; the
/// gateway itself only decodes.
pub fn encode_message(headers: &[(&str, HeaderValue)], payload: &[u8]) -> Vec<u8> {
    let mut h = Vec::new();
    for (name, value) in headers {
        h.push(name.len() as u8);
        h.extend_from_slice(name.as_bytes());
        match value {
            HeaderValue::Bool(true) => h.push(0),
            HeaderValue::Bool(false) => h.push(1),
            HeaderValue::Byte(v) => {
                h.push(2);
                h.extend_from_slice(&v.to_be_bytes());
            }
            HeaderValue::Short(v) => {
                h.push(3);
                h.extend_from_slice(&v.to_be_bytes());
            }
            HeaderValue::Int(v) => {
                h.push(4);
                h.extend_from_slice(&v.to_be_bytes());
            }
            HeaderValue::Long(v) => {
                h.push(5);
                h.extend_from_slice(&v.to_be_bytes());
            }
            HeaderValue::Bytes(v) => {
                h.push(6);
                h.extend_from_slice(&(v.len() as u16).to_be_bytes());
                h.extend_from_slice(v);
            }
            HeaderValue::String(v) => {
                h.push(7);
                h.extend_from_slice(&(v.len() as u16).to_be_bytes());
                h.extend_from_slice(v.as_bytes());
            }
            HeaderValue::Timestamp(v) => {
                h.push(8);
                h.extend_from_slice(&v.to_be_bytes());
            }
            HeaderValue::Uuid(v) => {
                h.push(9);
                h.extend_from_slice(v);
            }
        }
    }
    let total = (PRELUDE_LEN + h.len() + payload.len() + 4) as u32;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(&(h.len() as u32).to_be_bytes());
    let prelude_crc = crc32(&out);
    out.extend_from_slice(&prelude_crc.to_be_bytes());
    out.extend_from_slice(&h);
    out.extend_from_slice(payload);
    let crc = crc32(&out);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

/// Convenience for the common Bedrock shape: an `event` message with a JSON payload.
pub fn encode_event(event_type: &str, payload: &serde_json::Value) -> Vec<u8> {
    encode_message(
        &[
            (":message-type", HeaderValue::String("event".into())),
            (":event-type", HeaderValue::String(event_type.into())),
            (
                ":content-type",
                HeaderValue::String("application/json".into()),
            ),
        ],
        payload.to_string().as_bytes(),
    )
}

/// Convenience for an `exception` message with a JSON payload.
pub fn encode_exception(exception_type: &str, message: &str) -> Vec<u8> {
    encode_message(
        &[
            (":message-type", HeaderValue::String("exception".into())),
            (
                ":exception-type",
                HeaderValue::String(exception_type.into()),
            ),
            (
                ":content-type",
                HeaderValue::String("application/json".into()),
            ),
        ],
        serde_json::json!({ "message": message })
            .to_string()
            .as_bytes(),
    )
}

// ---- CRC-32 (IEEE 802.3, reflected, poly 0xEDB88320) -------------------------

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = crc_table();

pub fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c = CRC_TABLE[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn empty_message_has_the_documented_layout() {
        // The AWS spec's "empty message" vector: 16 bytes, no headers, no payload.
        let m = encode_message(&[], b"");
        assert_eq!(&m[..8], &[0, 0, 0, 0x10, 0, 0, 0, 0]);
        assert_eq!(&m[8..12], &[0x05, 0xc2, 0x48, 0xeb]);
        assert_eq!(&m[12..], &[0x7d, 0x98, 0xc8, 0xff]);
        let d = parse_message(&m).unwrap();
        assert!(d.headers.is_empty() && d.payload.is_empty());
    }

    #[test]
    fn round_trips_every_header_type() {
        let headers = vec![
            ("t", HeaderValue::Bool(true)),
            ("f", HeaderValue::Bool(false)),
            ("b", HeaderValue::Byte(-3)),
            ("s", HeaderValue::Short(-300)),
            ("i", HeaderValue::Int(70_000)),
            ("l", HeaderValue::Long(-1 << 40)),
            ("by", HeaderValue::Bytes(vec![0, 1, 255])),
            ("st", HeaderValue::String("héllo".into())),
            ("ts", HeaderValue::Timestamp(1_700_000_000_000)),
            ("u", HeaderValue::Uuid([7; 16])),
        ];
        let m = encode_message(&headers, b"{}");
        let d = parse_message(&m).unwrap();
        let expect: Vec<(String, HeaderValue)> = headers
            .into_iter()
            .map(|(n, v)| (n.to_string(), v))
            .collect();
        assert_eq!(d.headers, expect);
        assert_eq!(d.payload, b"{}");
        assert_eq!(d.header_str("st"), Some("héllo"));
        assert_eq!(d.header_str("i"), None, "non-string header is not a string");
    }

    #[test]
    fn decodes_messages_split_at_every_byte() {
        let mut wire = encode_event("messageStart", &json!({"role": "assistant"}));
        wire.extend(encode_event(
            "contentBlockDelta",
            &json!({"contentBlockIndex": 0, "delta": {"text": "Hi"}}),
        ));
        let mut dec = EventStreamDecoder::default();
        let mut got = Vec::new();
        for b in &wire {
            got.extend(dec.push(std::slice::from_ref(b)).unwrap());
        }
        assert!(dec.is_idle());
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].header_str(":event-type"), Some("messageStart"));
        assert_eq!(got[1].header_str(":event-type"), Some("contentBlockDelta"));

        // And all at once.
        let mut dec = EventStreamDecoder::default();
        assert_eq!(dec.push(&wire).unwrap(), got);
    }

    #[test]
    fn rejects_corrupted_prelude_and_payload() {
        let good = encode_event("messageStop", &json!({"stopReason": "end_turn"}));

        let mut bad = good.clone();
        bad[3] ^= 1; // length byte, prelude CRC no longer matches
        let err = EventStreamDecoder::default().push(&bad).unwrap_err();
        assert!(err.to_string().contains("prelude checksum"), "{err}");

        let mut bad = good.clone();
        let n = bad.len();
        bad[n - 6] ^= 0x20; // payload byte
        let mut dec = EventStreamDecoder::default();
        let err = dec.push(&bad).unwrap_err();
        assert!(err.to_string().contains("message checksum"), "{err}");
        // The decoder stays failed and holds no data.
        assert!(dec.push(&good).is_err());
        assert!(dec.is_idle());
    }

    #[test]
    fn refuses_oversized_and_undersized_lengths() {
        for total in [8u32, (MAX_MESSAGE_LEN + 1) as u32] {
            let mut p = Vec::new();
            p.extend_from_slice(&total.to_be_bytes());
            p.extend_from_slice(&0u32.to_be_bytes());
            let c = crc32(&p);
            p.extend_from_slice(&c.to_be_bytes());
            let err = EventStreamDecoder::default().push(&p).unwrap_err();
            assert!(err.to_string().contains("length out of range"), "{err}");
        }
        // Header length larger than the message.
        let mut p = Vec::new();
        p.extend_from_slice(&32u32.to_be_bytes());
        p.extend_from_slice(&20u32.to_be_bytes());
        let c = crc32(&p);
        p.extend_from_slice(&c.to_be_bytes());
        assert!(EventStreamDecoder::default().push(&p).is_err());
    }

    #[test]
    fn rejects_truncated_headers() {
        // Declares a 5-byte string header but supplies 1 byte.
        let mut body = vec![1u8, b'x', 7, 0, 5, b'a'];
        let total = (PRELUDE_LEN + body.len() + 4) as u32;
        let mut m = Vec::new();
        m.extend_from_slice(&total.to_be_bytes());
        m.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let c = crc32(&m);
        m.extend_from_slice(&c.to_be_bytes());
        m.append(&mut body);
        let c = crc32(&m);
        m.extend_from_slice(&c.to_be_bytes());
        let err = parse_message(&m).unwrap_err();
        assert!(err.to_string().contains("header truncated"), "{err}");
    }
}
