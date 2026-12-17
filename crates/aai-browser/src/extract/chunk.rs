//! Splitting a document into heading-scoped chunks within a token budget.

use serde::{Deserialize, Serialize};

/// A piece of a document small enough for one retrieval or prompt slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    pub index: usize,
    /// Headings enclosing this chunk, outermost first.
    pub heading_path: Vec<String>,
    pub text: String,
    /// See [`estimate_tokens`].
    pub estimated_tokens: usize,
}

/// Rough token estimate: one token per four characters, rounded up. This is a
/// model-independent approximation, not a tokenizer; budgets built on it need headroom.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

fn heading_of(paragraph: &str) -> Option<(usize, &str)> {
    let level = paragraph.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&level) && !paragraph.contains('\n') {
        paragraph[level..]
            .strip_prefix(' ')
            .map(|t| (level, t.trim()))
    } else {
        None
    }
}

/// Split markdown at headings, then pack paragraphs up to `max_tokens` per
/// chunk. A paragraph larger than the budget is split at whitespace.
pub fn chunk_markdown(markdown: &str, max_tokens: usize) -> Vec<Chunk> {
    let budget = max_tokens.max(16);
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_path: Vec<String> = Vec::new();
    let mut has_body = false;

    fn emit(chunks: &mut Vec<Chunk>, text: &mut String, path: &[String]) {
        let t = text.trim();
        if !t.is_empty() {
            chunks.push(Chunk {
                index: chunks.len(),
                heading_path: path.to_vec(),
                text: t.to_string(),
                estimated_tokens: estimate_tokens(t),
            });
        }
        text.clear();
    }

    for para in markdown
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        if let Some((level, title)) = heading_of(para) {
            if has_body {
                emit(&mut chunks, &mut current, &current_path);
                has_body = false;
            }
            path.truncate(level - 1);
            path.push(title.to_string());
            if current.is_empty() {
                current_path = path.clone();
            }
            // A run of headings with no body between them stays together.
            if !current.is_empty() {
                current.push_str("\n\n");
            }
            current.push_str(para);
            continue;
        }
        let para_tokens = estimate_tokens(para);
        if has_body && estimate_tokens(&current) + para_tokens > budget {
            emit(&mut chunks, &mut current, &current_path);
            current_path = path.clone();
        }
        if para_tokens > budget {
            // Oversize paragraph: flush any pending headings with its first piece.
            for piece in split_at_whitespace(para, budget * 4) {
                if !current.is_empty()
                    && estimate_tokens(&current) + estimate_tokens(&piece) > budget
                {
                    emit(&mut chunks, &mut current, &current_path);
                    current_path = path.clone();
                }
                if !current.is_empty() {
                    current.push_str("\n\n");
                }
                current.push_str(&piece);
                emit(&mut chunks, &mut current, &current_path);
                current_path = path.clone();
            }
            has_body = false;
            continue;
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(para);
        has_body = true;
    }
    emit(&mut chunks, &mut current, &current_path);
    chunks
}

fn split_at_whitespace(text: &str, max_chars: usize) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut cur = String::new();
    let mut cur_chars = 0usize;
    for word in text.split_inclusive(char::is_whitespace) {
        let n = word.chars().count();
        if cur_chars + n > max_chars && !cur.is_empty() {
            pieces.push(cur.trim().to_string());
            cur = String::new();
            cur_chars = 0;
        }
        if n > max_chars {
            // A single unbroken run longer than the budget: hard split by characters.
            let chars: Vec<char> = word.chars().collect();
            for part in chars.chunks(max_chars) {
                pieces.push(part.iter().collect::<String>().trim().to_string());
            }
            continue;
        }
        cur.push_str(word);
        cur_chars += n;
    }
    if !cur.trim().is_empty() {
        pieces.push(cur.trim().to_string());
    }
    pieces.retain(|p| !p.is_empty());
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_follow_headings_and_carry_their_path() {
        let md = "# Guide\n\nIntro text.\n\n## Install\n\nStep one.\n\nStep two.\n\n### Windows\n\nUse the installer.\n\n## Usage\n\nRun it.";
        let c = chunk_markdown(md, 200);
        let paths: Vec<Vec<&str>> = c
            .iter()
            .map(|c| c.heading_path.iter().map(String::as_str).collect())
            .collect();
        assert_eq!(
            paths,
            vec![
                vec!["Guide"],
                vec!["Guide", "Install"],
                vec!["Guide", "Install", "Windows"],
                vec!["Guide", "Usage"]
            ]
        );
        assert_eq!(c[1].text, "## Install\n\nStep one.\n\nStep two.");
        assert_eq!(
            c.iter().map(|c| c.index).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
    }

    #[test]
    fn consecutive_headings_stay_with_the_following_body() {
        let c = chunk_markdown("# A\n\n## B\n\nBody.", 200);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].text, "# A\n\n## B\n\nBody.");
        assert_eq!(c[0].heading_path, vec!["A".to_string()]);
    }

    #[test]
    fn sections_over_budget_are_split_and_every_chunk_fits() {
        let para = "word ".repeat(60); // 300 chars, 75 tokens
        let md = format!("# T\n\n{p}\n\n{p}\n\n{p}", p = para.trim());
        let c = chunk_markdown(&md, 100);
        assert_eq!(c.len(), 3);
        assert!(
            c.iter().all(|c| c.estimated_tokens <= 100),
            "{:?}",
            c.iter().map(|c| c.estimated_tokens).collect::<Vec<_>>()
        );
        assert!(c.iter().all(|c| c.heading_path == vec!["T".to_string()]));
    }

    #[test]
    fn a_single_huge_paragraph_is_split_at_whitespace_and_unbroken_runs_by_characters() {
        let c = chunk_markdown(&"lorem ipsum ".repeat(200), 50);
        assert!(c.len() > 5);
        assert!(c.iter().all(|c| c.estimated_tokens <= 50));
        assert!(
            c.iter()
                .all(|c| !c.text.starts_with(' ') && c.text.ends_with(['m']))
        );
        let c = chunk_markdown(&"x".repeat(1000), 50);
        assert_eq!(c.len(), 5);
        assert!(c.iter().all(|c| c.estimated_tokens <= 50));
    }

    #[test]
    fn empty_input_yields_no_chunks_and_estimate_rounds_up() {
        assert!(chunk_markdown("  \n\n ", 100).is_empty());
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens("ééé"), 1, "characters, not bytes");
    }
}
