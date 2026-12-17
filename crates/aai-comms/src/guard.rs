//! Communication efficiency guard configuration.
//!
//! Agents can talk each other into loops. The guard bounds how fast one author
//! may post in one channel and rejects immediate repeats of the same content.
//! The human owner is never limited.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardConfig {
    /// Maximum messages one author may post in one channel within `window_secs`.
    /// `0` disables rate limiting.
    pub max_messages: u32,
    pub window_secs: u64,
    /// The same author posting the same kind, body and payload in the same
    /// channel within this many seconds is rejected. `0` disables suppression.
    pub duplicate_window_secs: u64,
}

impl GuardConfig {
    /// No limits at all.
    pub const DISABLED: GuardConfig = GuardConfig {
        max_messages: 0,
        window_secs: 0,
        duplicate_window_secs: 0,
    };
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            max_messages: 30,
            window_secs: 60,
            duplicate_window_secs: 30,
        }
    }
}
