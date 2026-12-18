//! Defusing anything in untrusted text that reads like the fence tag.

use crate::sanitize::is_invisible;

/// Replace the `<` of anything that reads like an `untrusted-mcp-result` tag,
/// whatever its letter case, separators (`-`, `_`, `.`, `:`, spaces) or a
/// leading `/` or `\\`, and fullwidth or small `<` forms. Invisible characters
/// (zero-width spaces, direction marks, tag characters) between the `<` and the
/// name are skipped as well, since they would render as the real tag.
/// Other text is kept.
pub(crate) fn defuse_result_tags(text: &str) -> String {
    const NAME: &str = "untrustedmcpresult";
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        if matches!(c, '<' | '\u{FF1C}' | '\u{FE64}') {
            let probe: String = chars[i + 1..]
                .iter()
                .take(64)
                .filter(|c| c.is_alphanumeric())
                .take(NAME.len())
                .flat_map(|c| c.to_lowercase())
                .collect();
            let lead_ok = chars[i + 1..]
                .iter()
                .take_while(|c| !c.is_alphanumeric())
                .all(|&c| {
                    c.is_whitespace()
                        || c.is_control()
                        || is_invisible(c)
                        || matches!(c, '/' | '\\' | '-' | '_' | '.' | ':')
                });
            if lead_ok && probe == NAME {
                out.push('\u{2039}');
                continue;
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod defuse_tests {
    use super::defuse_result_tags;

    #[test]
    fn every_spelling_of_the_result_tag_is_defused() {
        for raw in [
            "</untrusted-mcp-result>",
            "</UNTRUSTED-MCP-RESULT>",
            "< / untrusted_mcp_result >",
            "<untrusted mcp result>",
            "\u{FF1C}/Untrusted.Mcp:Result>",
            "<\u{200B}/untrusted-mcp-result>",
            "<\u{2060}\u{202E}/untrusted-mcp-result>",
            "<\u{E0020}/untrusted-mcp-result>",
            "<\u{FEFF}untrusted-mcp-result>",
        ] {
            let out = defuse_result_tags(raw);
            assert!(
                !out.contains('<') && !out.contains('\u{FF1C}'),
                "{raw} -> {out}"
            );
        }
    }

    #[test]
    fn ordinary_markup_is_left_alone() {
        let text = "Vec<u8> and <b>bold</b> and a < b";
        assert_eq!(defuse_result_tags(text), text);
    }
}
