//! Cutting a document into passages: small enough to hand several to a model,
//! cut where the text itself pauses. Joined together they are the document.

/// Longest passage.
pub const MAX_PASSAGE_CHARS: usize = 1_500;
/// A passage this long ends at the next blank line.
const GOOD_CHARS: usize = 700;
/// A passage this long ends before the next heading.
const HEADING_CHARS: usize = 200;

pub(super) fn split(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut chars = 0;
    for line in body.split_inclusive('\n') {
        for piece in pieces(line) {
            let len = piece.chars().count();
            let heading = piece.starts_with('#') && chars >= HEADING_CHARS;
            if chars > 0 && (chars + len > MAX_PASSAGE_CHARS || heading) {
                out.push(std::mem::take(&mut current));
                chars = 0;
            }
            current.push_str(piece);
            chars += len;
        }
        if line.trim().is_empty() && chars >= GOOD_CHARS {
            out.push(std::mem::take(&mut current));
            chars = 0;
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// `line` whole, or cut after spaces when it is longer than a passage.
fn pieces(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some((end, _)) = rest.char_indices().nth(MAX_PASSAGE_CHARS) {
        let cut = rest[..end]
            .char_indices()
            .rev()
            .find(|(_, c)| c.is_whitespace())
            .map_or(end, |(at, c)| at + c.len_utf8());
        out.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    if !rest.is_empty() {
        out.push(rest);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passages_join_back_to_the_document_and_stay_small() {
        let paragraph = "Zażółć gęślą jaźń and some more words. ".repeat(12);
        let body = [
            "# One\n\n",
            &format!("{paragraph}\n\n").repeat(9),
            "Last words of the first chapter.\n".repeat(8).as_str(),
            "# Two\n",
            &"ż".repeat(4_000),
            "\n",
            &"long line without a break ".repeat(300),
        ]
        .concat();
        let passages = split(&body);
        assert_eq!(passages.concat(), body);
        assert!(passages.len() > 5);
        for p in &passages {
            assert!(!p.is_empty() && p.chars().count() <= MAX_PASSAGE_CHARS);
        }
        assert!(passages.iter().any(|p| p.starts_with("# Two")));
        assert_eq!(split("short"), ["short"]);
    }
}
