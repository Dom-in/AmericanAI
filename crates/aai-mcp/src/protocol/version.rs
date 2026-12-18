//! Protocol revisions this client speaks.
//!
//! Revision 2026-07-28 ("modern") is stateless: every request carries its
//! protocol version and capabilities in `_meta`, and there is no handshake.
//! Revisions up to 2025-11-25 ("legacy") open with an `initialize` handshake.
//! Both eras are in the field, so the client probes and falls back.

use serde::{Deserialize, Serialize};

/// The stateless revision.
pub const MODERN: &str = "2026-07-28";

/// Handshake-based revisions, newest first. The newest is offered in
/// `initialize`; a server may answer with any of them.
pub const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Which lifecycle a server follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Era {
    /// Per-request metadata, no handshake (2026-07-28 and later).
    Modern,
    /// `initialize` handshake (2025-11-25 and earlier).
    Legacy,
}

/// JSON-RPC error codes defined by the modern revision. Receiving one proves
/// the peer is a modern server, whatever else went wrong.
pub const HEADER_MISMATCH: i64 = -32020;
pub const MISSING_CLIENT_CAPABILITY: i64 = -32021;
pub const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

pub fn is_modern_error(code: i64) -> bool {
    matches!(
        code,
        HEADER_MISMATCH | MISSING_CLIENT_CAPABILITY | UNSUPPORTED_PROTOCOL_VERSION
    )
}

pub fn is_supported_legacy(version: &str) -> bool {
    LEGACY.contains(&version)
}

/// Pick what to speak from a server's advertised list: the modern revision if
/// offered, otherwise the newest legacy revision both sides know.
pub fn choose(offered: &[String]) -> Option<(Era, &'static str)> {
    if offered.iter().any(|v| v == MODERN) {
        return Some((Era::Modern, MODERN));
    }
    LEGACY
        .iter()
        .find(|ours| offered.iter().any(|theirs| theirs == *ours))
        .map(|v| (Era::Legacy, *v))
}

/// `_meta` keys of the modern revision.
pub mod meta {
    pub const PROTOCOL_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
    pub const CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
    pub const CLIENT_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
    pub const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";
    pub const SUBSCRIPTION_ID: &str = "io.modelcontextprotocol/subscriptionId";
    pub const PROGRESS_TOKEN: &str = "progressToken";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn modern_is_preferred_then_newest_common_legacy() {
        assert_eq!(
            choose(&offered(&["2025-11-25", "2026-07-28"])),
            Some((Era::Modern, MODERN))
        );
        assert_eq!(
            choose(&offered(&["2024-11-05", "2025-06-18"])),
            Some((Era::Legacy, "2025-06-18"))
        );
        assert_eq!(choose(&offered(&["2099-01-01"])), None);
        assert_eq!(choose(&[]), None);
    }

    #[test]
    fn only_spec_defined_codes_identify_a_modern_server() {
        assert!(is_modern_error(-32022));
        assert!(!is_modern_error(-32601));
        assert!(!is_modern_error(-32000));
    }
}
