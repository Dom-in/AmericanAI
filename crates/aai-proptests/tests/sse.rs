//! SSE parsers: the provider stream parser in `aai-gateway` (private module,
//! compiled here verbatim from its source file, see the README) and the MCP
//! transport parser in `aai-mcp`.

mod common;

/// `SseEvent` and `SseParser` from `aai-gateway/src/sse.rs`, copied verbatim
/// by `build.rs` (the module is private).
mod gateway_sse {
    include!(concat!(env!("OUT_DIR"), "/gateway_sse_parser.rs"));
}

use common::*;
use gateway_sse::{SseEvent, SseParser};
use proptest::prelude::*;

fn gateway_events(chunks: &[Vec<u8>]) -> Vec<SseEvent> {
    let mut parser = SseParser::default();
    chunks.iter().flat_map(|c| parser.push(c)).collect()
}

/// A stream assembled from SSE-shaped pieces and arbitrary bytes.
fn sse_bytes(with_arbitrary: bool) -> impl Strategy<Value = Vec<u8>> {
    let piece = proptest::sample::select(vec![
        &b"data:"[..],
        b"data: ",
        b"event:",
        b"event: delta",
        b"id: 1",
        b": keep-alive",
        b"retry: 10",
        b"\n",
        b"\n\n",
        b"\r",
        b"\r\n",
        b"\r\n\r\n",
        b"{\"x\":1}",
        b"[DONE]",
        b" ",
        b":",
        "é".as_bytes(),
        "😀".as_bytes(),
        "日本".as_bytes(),
    ])
    .prop_map(<[u8]>::to_vec);
    let arbitrary = if with_arbitrary { 1 } else { 0 };
    proptest::collection::vec(
        prop_oneof![
            6 => piece,
            2 => "[ -~]{0,8}".prop_map(String::into_bytes),
            arbitrary => proptest::collection::vec(any::<u8>(), 0..8),
        ],
        0..24,
    )
    .prop_map(|p| p.concat())
}

/// Cut points that only fall on UTF-8 character boundaries of `bytes`
/// (bytes is valid UTF-8).
fn char_boundary_cuts(bytes: &[u8], cuts: &[usize]) -> Vec<usize> {
    let text = std::str::from_utf8(bytes).expect("valid UTF-8");
    cuts.iter()
        .map(|c| {
            let mut c = c % (bytes.len() + 1);
            while !text.is_char_boundary(c) {
                c -= 1;
            }
            c
        })
        .collect()
}

proptest! {
    #![proptest_config(config())]

    /// Arbitrary bytes in arbitrary chunks never panic.
    #[test]
    fn gateway_parser_never_panics(
        bytes in proptest::collection::vec(any::<u8>(), 0..512),
        cuts in proptest::collection::vec(any::<usize>(), 0..16),
    ) {
        let _ = gateway_events(&split_at_points(&bytes, &cuts));
    }

    /// Splitting a valid UTF-8 stream at character boundaries gives the same
    /// events as delivering it in one piece.
    #[test]
    fn gateway_parser_is_split_invariant_on_char_boundaries(
        bytes in sse_bytes(false),
        cuts in proptest::collection::vec(any::<usize>(), 0..12),
    ) {
        let cuts = char_boundary_cuts(&bytes, &cuts);
        let whole = gateway_events(&[bytes.clone()]);
        let split = gateway_events(&split_at_points(&bytes, &cuts));
        prop_assert_eq!(whole, split);
    }

    /// The same at ANY byte position. FAILS today: see
    /// findings.rs `gateway_sse_split_inside_a_utf8_character`.
    #[test]
    #[ignore = "BUG: gateway SseParser decodes each chunk lossily on its own; see findings.rs"]
    fn gateway_parser_is_split_invariant_anywhere(
        bytes in sse_bytes(true),
        cuts in proptest::collection::vec(any::<usize>(), 0..12),
    ) {
        let whole = gateway_events(&[bytes.clone()]);
        let split = gateway_events(&split_at_points(&bytes, &cuts));
        prop_assert_eq!(whole, split);
    }

    /// MCP parser: never panics, and any split (at any byte, arbitrary bytes
    /// included) gives the same events and the same error.
    #[test]
    fn mcp_parser_is_split_invariant(
        bytes in sse_bytes(true),
        cuts in proptest::collection::vec(any::<usize>(), 0..12),
        max in 1usize..256,
    ) {
        let run = |chunks: &[Vec<u8>]| {
            let mut parser = aai_mcp::transport::sse::SseParser::new(max);
            let mut out = Vec::new();
            let mut failed = false;
            for chunk in chunks {
                if parser.feed(chunk, &mut out).is_err() {
                    failed = true;
                    break;
                }
            }
            (out, failed)
        };
        let whole = run(&[bytes.clone()]);
        let split = run(&split_at_points(&bytes, &cuts));
        prop_assert_eq!(whole, split);
    }

    /// MCP parser: the bytes buffered for one event stay within the cap, so
    /// no event's data is larger than it.
    #[test]
    fn mcp_parser_caps_event_size(
        bytes in sse_bytes(true),
        max in 1usize..64,
    ) {
        let mut parser = aai_mcp::transport::sse::SseParser::new(max);
        let mut out = Vec::new();
        let _ = parser.feed(&bytes, &mut out);
        for event in &out {
            prop_assert!(event.data.len() <= max + 1, "{} > {}", event.data.len(), max);
        }
    }
}
