//! Fenced blocks that preparers write into a run's role instructions (the
//! lessons and the skills blocks), found and replaced wherever they are.
//!
//! A block starts at a line that is exactly its opening marker and ends at
//! the next line that is exactly its closing marker (surrounding whitespace
//! ignored). Markers written inline in the owner's own instructions are not
//! blocks. The text inside a block is defused by the preparer that wrote it,
//! so it cannot contain a marker line itself.

use std::ops::Range;

/// Byte range of the first complete block, including a trailing newline.
pub(crate) fn find_block(text: &str, begin: &str, end: &str) -> Option<Range<usize>> {
    let mut offset = 0;
    let mut start = None;
    for line in text.split_inclusive('\n') {
        let marker = line.trim();
        match start {
            None if marker == begin => start = Some(offset),
            Some(s) if marker == end => return Some(s..offset + line.len()),
            _ => {}
        }
        offset += line.len();
    }
    None
}

/// Join two pieces of instructions with one blank line, dropping empty ones.
pub(crate) fn join(before: &str, after: &str) -> String {
    let before = before.trim_end();
    let after = after.trim_start_matches(['\n', '\r']);
    match (before.is_empty(), after.trim().is_empty()) {
        (_, true) => before.to_string(),
        (true, false) => after.to_string(),
        (false, false) => format!("{before}\n\n{after}"),
    }
}

/// `text` without any block delimited by `begin` / `end`, wherever they are;
/// unchanged when there is none.
pub(crate) fn strip_block(text: &str, begin: &str, end: &str) -> String {
    let Some(first) = find_block(text, begin, end) else {
        return text.to_string();
    };
    let mut out = join(&text[..first.start], &text[first.end..]);
    while let Some(r) = find_block(&out, begin, end) {
        out = join(&out[..r.start], &out[r.end..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: &str = "<x>";
    const E: &str = "</x>";

    #[test]
    fn blocks_are_found_anywhere_and_all_removed() {
        let text = "intro\n\n<x>\na\n</x>\n\nmiddle\n  <x>\nb\n</x>  \n\nend";
        assert_eq!(strip_block(text, B, E), "intro\n\nmiddle\n\nend");
        assert_eq!(strip_block("<x>\na\n</x>", B, E), "");
        assert_eq!(strip_block("<x>\na\n</x>\n\ntail", B, E), "tail");
    }

    #[test]
    fn inline_or_unterminated_markers_are_not_blocks() {
        for text in [
            "Never write <x> in prose.",
            "say <x>\nthen </x> inline",
            "<x>\nunterminated",
            "a\n</x>\n<x>\n",
        ] {
            assert_eq!(strip_block(text, B, E), text);
        }
    }
}
