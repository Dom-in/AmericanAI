//! Platform layer. Everything that touches the operating system lives behind
//! this module, with one implementation for Windows and one that reports
//! `Unsupported` everywhere else, so the portable modules above contain no
//! `cfg` and no `unsafe`.

#[cfg(all(windows, not(aai_wintest_stub)))]
mod windows;
#[cfg(all(windows, not(aai_wintest_stub)))]
pub(crate) use self::windows::*;

#[cfg(not(all(windows, not(aai_wintest_stub))))]
mod stub;
#[cfg(not(all(windows, not(aai_wintest_stub))))]
pub(crate) use self::stub::*;

use crate::uia::FlatNode;

/// Result of walking an accessibility tree.
pub(crate) struct WalkedTree {
    pub nodes: Vec<FlatNode>,
    /// A limit was hit, or part of the tree vanished while it was being read.
    pub truncated: bool,
}
