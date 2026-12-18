//! `aai-mcp::result`: `McpToolResult::to_model_text` and its private
//! `defuse_result_tags`, exercised through the public API.

mod common;

use aai_mcp::protocol::types::{RawContent, RawToolResult};
use aai_mcp::{McpToolResult, ResultLimits};
use common::*;
use proptest::prelude::*;
use serde_json::Value;

const OPENERS: &[&str] = &["<", "\u{FF1C}", "\u{FE64}"];

/// What `defuse_result_tags` documents: letter case, `-`, `_`, `.`, `:`,
/// spaces, a leading `/` or `\`, fullwidth or small `<`.
fn gap(c: char) -> bool {
    c.is_whitespace() || matches!(c, '/' | '\\' | '-' | '_' | '.' | ':')
}

fn sep(c: char) -> bool {
    c.is_whitespace() || matches!(c, '-' | '_' | '.' | ':')
}

/// Working `untrusted-mcp-result` tags in `text`.
pub fn working(text: &str) -> usize {
    working_tags(text, OPENERS, gap, sep, "untrustedmcpresult")
}

fn mcp_text() -> impl Strategy<Value = String> {
    let openers = vec!["<".to_string(), "\u{FF1C}".into(), "\u{FE64}".into()];
    let gaps: Vec<String> = ["/", "\\", " ", "\n", "-", "_", ".", ":"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let seps: Vec<String> = ["-", "_", ".", ":", " ", "\t"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    proptest::collection::vec(
        prop_oneof![
            2 => tag_attack(openers, gaps, "untrusted-mcp-result", seps),
            3 => filler(),
        ],
        0..6,
    )
    .prop_map(|p| p.concat())
}

/// Content items whose rendering the code defuses.
fn defused_item() -> impl Strategy<Value = RawContent> {
    prop_oneof![
        3 => mcp_text().prop_map(|text| RawContent::Text { text }),
        1 => (mcp_text(), proptest::option::of(mcp_text()), proptest::option::of(mcp_text()))
            .prop_map(|(uri, name, description)| RawContent::ResourceLink {
                uri, name, description, mime_type: None,
            }),
        1 => (mcp_text(), proptest::option::of(mcp_text()), proptest::option::of("[A-Za-z0-9+/]{0,8}"))
            .prop_map(|(uri, text, blob)| RawContent::Resource {
                uri, mime_type: None, text, blob,
            }),
        1 => mcp_text().prop_map(|kind| RawContent::Unknown { kind }),
    ]
}

fn render(content: Vec<RawContent>, structured: Option<Value>, limits: &ResultLimits) -> String {
    let raw = RawToolResult {
        content,
        structured,
        is_error: false,
    };
    McpToolResult::from_raw("mcp.s.echo", "s", raw, limits, 0).to_model_text()
}

proptest! {
    #![proptest_config(config())]

    /// Each content item, rendered on its own, cannot add a working tag: the
    /// output holds exactly the real opening and closing tag.
    #[test]
    fn a_single_item_cannot_escape(item in defused_item(), structured in proptest::option::of(mcp_text())) {
        let structured = structured.map(|s| serde_json::json!({ "s": s }));
        let rendered = render(vec![item], structured, &ResultLimits::default());
        prop_assert_eq!(working(&rendered), 2, "{:?}", rendered);
        prop_assert!(rendered.ends_with("</untrusted-mcp-result>"));
    }

    /// Truncation (tiny text budget) never leaves a working tag either.
    #[test]
    fn truncated_items_cannot_escape(text in mcp_text(), budget in 0usize..40) {
        let limits = ResultLimits { max_text_bytes: budget, ..ResultLimits::default() };
        let rendered = render(vec![RawContent::Text { text }], None, &limits);
        prop_assert_eq!(working(&rendered), 2, "{:?}", rendered);
    }

    /// Several items and every field together. This is the full property; it
    /// FAILS today (see tests/findings.rs: items are defused one by one, then
    /// joined, and image/audio MIME types are not defused at all).
    #[test]
    #[ignore = "BUG: see findings.rs mcp_* tests; run with --ignored to reproduce"]
    fn the_whole_result_cannot_escape(
        items in proptest::collection::vec(
            prop_oneof![
                4 => defused_item(),
                1 => mcp_text().prop_map(|mime_type| RawContent::Image { data: "AAAA".into(), mime_type }),
            ],
            0..4,
        ),
    ) {
        let rendered = render(items, None, &ResultLimits::default());
        prop_assert_eq!(working(&rendered), 2, "{:?}", rendered);
    }

    /// Arbitrary Unicode in every field never panics.
    #[test]
    fn arbitrary_fields_never_panic(
        texts in proptest::collection::vec(".{0,64}", 0..6),
        budget in 0usize..300,
    ) {
        let items = texts
            .iter()
            .enumerate()
            .map(|(i, t)| match i % 4 {
                0 => RawContent::Text { text: t.clone() },
                1 => RawContent::Image { data: t.clone(), mime_type: t.clone() },
                2 => RawContent::ResourceLink { uri: t.clone(), name: Some(t.clone()), description: None, mime_type: Some(t.clone()) },
                _ => RawContent::Resource { uri: t.clone(), mime_type: None, text: Some(t.clone()), blob: None },
            })
            .collect();
        let limits = ResultLimits {
            max_text_bytes: budget,
            max_binary_bytes: budget,
            max_structured_bytes: budget,
            max_items: 3,
        };
        let structured = Some(Value::Array(texts.iter().cloned().map(Value::String).collect()));
        let rendered = render(items, structured, &limits);
        prop_assert!(rendered.ends_with("</untrusted-mcp-result>"));
    }
}
