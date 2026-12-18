//! Wire-level vocabulary of the Model Context Protocol: revisions, JSON-RPC
//! framing, the typed views of server payloads, and HTTP header mirroring.
//!
//! Everything parsed here comes from an untrusted peer. Parsing is tolerant
//! (unknown fields ignored, bad entries skipped and reported) and never panics.

pub mod headers;
pub mod jsonrpc;
pub mod types;
pub mod version;
