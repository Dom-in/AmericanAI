//! Size and count limits applied to untrusted content.

use serde::{Deserialize, Serialize};

/// Hard caps enforced while fetching, extracting, hashing and reading.
///
/// The defaults are generous for packaged expertise (text, a few templates and
/// small scripts) and far below anything that could exhaust a desktop's disk
/// or memory. They are enforced on bytes actually processed, never on sizes a
/// package declares about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Largest archive file accepted, compressed.
    pub max_archive_bytes: u64,
    /// Largest total size of a package once unpacked.
    pub max_total_bytes: u64,
    /// Largest single file in a package.
    pub max_file_bytes: u64,
    /// Most entries (files and directories) in a package.
    pub max_files: usize,
    /// Highest allowed ratio of unpacked to packed size, per entry and overall.
    pub max_compression_ratio: u64,
    /// The ratio check only applies once this many bytes have been unpacked,
    /// so tiny highly-compressible files do not trip it.
    pub ratio_floor_bytes: u64,
    /// Largest `SKILL.md` accepted.
    pub max_skill_md_bytes: u64,
    /// Largest bundled file `read_file` will return.
    pub max_read_bytes: u64,
    /// Largest document accepted from an HTTP index source.
    pub max_index_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_archive_bytes: 32 * 1024 * 1024,
            max_total_bytes: 64 * 1024 * 1024,
            max_file_bytes: 16 * 1024 * 1024,
            max_files: 2000,
            max_compression_ratio: 100,
            ratio_floor_bytes: 1024 * 1024,
            max_skill_md_bytes: 512 * 1024,
            max_read_bytes: 1024 * 1024,
            max_index_bytes: 1024 * 1024,
        }
    }
}
