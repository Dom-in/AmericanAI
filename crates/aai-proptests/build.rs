//! Copies the SSE parser (`SseEvent` and `SseParser`, nothing else) out of
//! `aai-gateway/src/sse.rs`, whose module is private, so the tests can run it
//! unchanged. See the README.

use std::path::Path;

fn main() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../aai-gateway/src/sse.rs");
    println!("cargo:rerun-if-changed={}", source.display());
    let text = std::fs::read_to_string(&source).expect("read aai-gateway/src/sse.rs");
    let start = text
        .find("pub struct SseEvent")
        .expect("aai-gateway/src/sse.rs no longer defines `pub struct SseEvent`");
    // Keep the attributes directly above the struct.
    let start = text[..start].rfind("\n\n").map_or(0, |i| i + 2);
    let end = text[start..]
        .find("\npub fn ")
        .map(|i| start + i)
        .expect("aai-gateway/src/sse.rs: no function after the parser");
    let parser = &text[start..end];
    assert!(
        parser.contains("impl SseParser"),
        "aai-gateway/src/sse.rs layout changed: SseParser impl not found before the first function"
    );
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("gateway_sse_parser.rs");
    std::fs::write(out, parser).expect("write extracted parser");
}
