//! A small Markdown block reader: headings, paragraphs, list items and fenced
//! code blocks, each with its 1-based line. Enough to read CONTRIBUTING files
//! as data; it does not render anything.

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Block {
    Heading {
        text: String,
        line: u32,
    },
    Paragraph {
        text: String,
        line: u32,
    },
    Item {
        text: String,
        line: u32,
    },
    Code {
        lang: String,
        /// Lines of the block with their 1-based line numbers.
        lines: Vec<(String, u32)>,
    },
}

/// A block and the heading of the section it is in.
#[derive(Debug, Clone)]
pub(crate) struct Placed {
    pub section: String,
    pub block: Block,
}

fn n(i: usize) -> u32 {
    u32::try_from(i + 1).unwrap_or(u32::MAX)
}

/// An open code fence: the fence string, the language and the lines with
/// their line numbers.
type OpenFence = (String, String, Vec<(String, u32)>);

pub(crate) fn parse(text: &str) -> Vec<Placed> {
    let mut out: Vec<Placed> = Vec::new();
    let mut section = String::new();
    let mut para: Option<(String, u32, bool)> = None; // text, line, is_item
    let mut code: Option<OpenFence> = None;

    let flush = |para: &mut Option<(String, u32, bool)>, out: &mut Vec<Placed>, section: &str| {
        if let Some((text, line, item)) = para.take() {
            let text = text.trim().to_string();
            if !text.is_empty() {
                let block = if item {
                    Block::Item { text, line }
                } else {
                    Block::Paragraph { text, line }
                };
                out.push(Placed {
                    section: section.to_string(),
                    block,
                });
            }
        }
    };

    for (i, raw) in text.lines().enumerate() {
        let trimmed = raw.trim_start();
        if let Some((fence, lang, lines)) = code.as_mut() {
            if trimmed.starts_with(fence.as_str()) && trimmed.trim() == fence.as_str() {
                out.push(Placed {
                    section: section.clone(),
                    block: Block::Code {
                        lang: std::mem::take(lang),
                        lines: std::mem::take(lines),
                    },
                });
                code = None;
            } else {
                lines.push((raw.to_string(), n(i)));
            }
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("```")
            .map(|r| ("```", r))
            .or_else(|| trimmed.strip_prefix("~~~").map(|r| ("~~~", r)))
        {
            flush(&mut para, &mut out, &section);
            let lang = rest.1.trim().split([' ', '{', ',']).next().unwrap_or("");
            code = Some((rest.0.to_string(), lang.to_ascii_lowercase(), Vec::new()));
            continue;
        }
        if trimmed.starts_with('#') {
            flush(&mut para, &mut out, &section);
            let text = trimmed
                .trim_start_matches('#')
                .trim()
                .trim_end_matches('#')
                .trim();
            section = text.to_string();
            out.push(Placed {
                section: section.clone(),
                block: Block::Heading {
                    text: text.to_string(),
                    line: n(i),
                },
            });
            continue;
        }
        if trimmed.trim().is_empty() {
            flush(&mut para, &mut out, &section);
            continue;
        }
        let item = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
            .or_else(|| {
                let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
                (digits > 0)
                    .then(|| trimmed[digits..].strip_prefix(". "))
                    .flatten()
            });
        match item {
            Some(rest) => {
                flush(&mut para, &mut out, &section);
                para = Some((rest.to_string(), n(i), true));
            }
            None => match para.as_mut() {
                Some((t, _, _)) => {
                    t.push(' ');
                    t.push_str(trimmed.trim());
                }
                None => para = Some((trimmed.trim().to_string(), n(i), false)),
            },
        }
    }
    flush(&mut para, &mut out, &section);
    if let Some((_, lang, lines)) = code {
        // Unterminated fence: keep what was read.
        out.push(Placed {
            section,
            block: Block::Code { lang, lines },
        });
    }
    out
}

/// Text with Markdown emphasis markers removed (`**dev**` -> `dev`).
pub(crate) fn plain(text: &str) -> String {
    text.replace("**", "").replace("__", "")
}

/// Backticked spans in `text`.
pub(crate) fn code_spans(text: &str) -> Vec<String> {
    text.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sections_items_and_code_with_lines() {
        let md = "# T\n\n## Build\n\nRun:\n\n```powershell\ncargo fmt --all\n```\n\n- one\n- two\n  more\n";
        let b = parse(md);
        let code = b
            .iter()
            .find_map(|p| match &p.block {
                Block::Code { lang, lines } => {
                    Some((p.section.clone(), lang.clone(), lines.clone()))
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(code.0, "Build");
        assert_eq!(code.1, "powershell");
        assert_eq!(code.2, vec![("cargo fmt --all".to_string(), 8)]);
        let items: Vec<_> = b
            .iter()
            .filter_map(|p| match &p.block {
                Block::Item { text, line } => Some((text.clone(), *line)),
                _ => None,
            })
            .collect();
        assert_eq!(items, vec![("one".into(), 11), ("two more".into(), 12)]);
        assert_eq!(code_spans("a `x` b `y z`"), vec!["x", "y z"]);
    }
}
