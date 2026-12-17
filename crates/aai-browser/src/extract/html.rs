//! HTML to readable text and markdown.
//!
//! The parser is html5ever (through `scraper`), so the tree walked here is the
//! tree a browser would build from the same bytes. Content a human reader
//! would not see is removed and counted: scripts, styles, comments, and
//! elements hidden with `hidden`, `aria-hidden="true"`, inline styles
//! (`display:none`, `visibility:hidden`, zero size, zero opacity, zero font
//! size, off-screen positioning, clipping) or well-known utility classes.
//!
//! Limit, stated plainly: hiding done by external or embedded style sheets
//! under arbitrary class names, or by script, is not detected. No CSS engine
//! runs here. The stripping reduces exposure; it does not make content safe.

use super::{Heading, Link, StrippedReport};
use scraper::{ElementRef, Html, Node};
use std::collections::{BTreeMap, HashSet};
use url::Url;

const NON_VISIBLE: [&str; 14] = [
    "script", "style", "noscript", "template", "iframe", "object", "embed", "svg", "canvas",
    "select", "textarea", "button", "input", "head",
];
const BOILERPLATE: [&str; 3] = ["nav", "aside", "footer"];
const HIDDEN_CLASSES: [&str; 8] = [
    "hidden",
    "d-none",
    "sr-only",
    "visually-hidden",
    "invisible",
    "screen-reader-text",
    "is-hidden",
    "u-hidden",
];
const META_KEYS: [&str; 10] = [
    "description",
    "author",
    "keywords",
    "og:title",
    "og:description",
    "og:site_name",
    "og:type",
    "article:published_time",
    "article:modified_time",
    "article:author",
];
const MAX_LINKS: usize = 1000;
const MAX_HIDDEN_SAMPLE: usize = 20_000;
const MAX_META_VALUE: usize = 500;

pub(crate) struct HtmlExtraction {
    pub title: Option<String>,
    pub language: Option<String>,
    pub text: String,
    pub markdown: String,
    pub headings: Vec<Heading>,
    pub links: Vec<Link>,
    pub metadata: BTreeMap<String, String>,
    pub stripped: StrippedReport,
    /// Text of removed hidden elements, kept only so it can be scanned for
    /// injection attempts. Never part of the document given to a model.
    pub hidden_text: String,
}

enum Inline {
    Text(String),
    Link { text: String, url: String },
    Break,
}

enum Block {
    Heading(u8, String),
    Para(Vec<Inline>),
    Item {
        depth: usize,
        marker: String,
        inlines: Vec<Inline>,
    },
    Quote(Vec<Inline>),
    Pre(String),
}

#[derive(Clone)]
enum Kind {
    Para,
    Quote,
    Item {
        depth: usize,
        marker: String,
        used: bool,
    },
}

struct Walker<'a> {
    base: Url,
    root: ElementRef<'a>,
    emitting: bool,
    link_depth: usize,
    blocks: Vec<Block>,
    inline: Vec<Inline>,
    kinds: Vec<Kind>,
    lists: Vec<Option<u32>>,
    links: Vec<Link>,
    seen_links: HashSet<String>,
    headings: Vec<Heading>,
    stripped: StrippedReport,
    hidden_text: String,
}

pub(crate) fn extract_html(html: &str, final_url: &Url) -> HtmlExtraction {
    let doc = Html::parse_document(html);
    let mut stripped = StrippedReport::default();
    let mut title: Option<String> = None;
    let mut language: Option<String> = None;
    let mut metadata: BTreeMap<String, String> = BTreeMap::new();
    let mut base = final_url.clone();
    let mut main: Option<ElementRef> = None;
    let mut articles: Vec<ElementRef> = Vec::new();
    let mut body: Option<ElementRef> = None;

    for node in doc.tree.root().descendants() {
        if let Node::Comment(c) = node.value() {
            stripped.comments += 1;
            stripped.comment_chars += c.chars().count();
            continue;
        }
        let Some(el) = ElementRef::wrap(node) else {
            continue;
        };
        let e = el.value();
        match e.name() {
            "html" => {
                if language.is_none() {
                    language = e
                        .attr("lang")
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty() && l.len() <= 35);
                }
            }
            "title" => {
                // Only the document title, not <title> inside <svg>.
                let in_head = el
                    .parent()
                    .and_then(ElementRef::wrap)
                    .is_some_and(|p| p.value().name() == "head");
                if title.is_none() && in_head {
                    title =
                        Some(collapse(&el.text().collect::<String>())).filter(|t| !t.is_empty());
                }
            }
            "base" => {
                if let Some(href) = e.attr("href")
                    && let Ok(u) = final_url.join(href.trim())
                    && matches!(u.scheme(), "http" | "https")
                {
                    base = u;
                }
            }
            "meta" => {
                let key = e
                    .attr("name")
                    .or_else(|| e.attr("property"))
                    .map(|k| k.trim().to_ascii_lowercase());
                if let (Some(key), Some(content)) = (key, e.attr("content"))
                    && META_KEYS.contains(&key.as_str())
                {
                    let value: String = collapse(content).chars().take(MAX_META_VALUE).collect();
                    if !value.is_empty() {
                        metadata.entry(key).or_insert(value);
                    }
                }
            }
            "link" => {
                let is_canonical = e.attr("rel").is_some_and(|r| {
                    r.split_ascii_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("canonical"))
                });
                if is_canonical
                    && let Some(href) = e.attr("href")
                    && let Ok(u) = final_url.join(href.trim())
                    && matches!(u.scheme(), "http" | "https")
                {
                    metadata
                        .entry("canonical".to_string())
                        .or_insert(u.to_string());
                }
            }
            "body" => {
                if body.is_none() {
                    body = Some(el);
                }
            }
            "main" => {
                if main.is_none() {
                    main = Some(el);
                }
            }
            "article" => articles.push(el),
            _ => {
                if main.is_none()
                    && e.attr("role")
                        .is_some_and(|r| r.eq_ignore_ascii_case("main"))
                {
                    main = Some(el);
                }
            }
        }
    }

    // Main content: <main>/role=main, or a lone <article>, when it holds a
    // meaningful amount of text; otherwise the whole body.
    let substantial =
        |el: &ElementRef| el.text().map(|t| t.trim().chars().count()).sum::<usize>() >= 200;
    let walk_from = body.unwrap_or_else(|| doc.root_element());
    let (root, root_name) = match (main, articles.as_slice()) {
        (Some(m), _) if substantial(&m) => (m, "main"),
        (_, [only]) if substantial(only) => (*only, "article"),
        _ => (walk_from, "body"),
    };
    stripped.content_root = root_name.to_string();

    let mut w = Walker {
        base,
        root,
        emitting: false,
        link_depth: 0,
        blocks: Vec::new(),
        inline: Vec::new(),
        kinds: vec![Kind::Para],
        lists: Vec::new(),
        links: Vec::new(),
        seen_links: HashSet::new(),
        headings: Vec::new(),
        stripped,
        hidden_text: String::new(),
    };
    w.element(walk_from);
    w.flush();

    let text = render(&w.blocks, false);
    let markdown = render(&w.blocks, true);
    if title.is_none() {
        title = metadata.get("og:title").cloned().or_else(|| {
            w.headings
                .iter()
                .find(|h| h.level == 1)
                .map(|h| h.text.clone())
        });
    }
    HtmlExtraction {
        title,
        language,
        text,
        markdown,
        headings: w.headings,
        links: w.links,
        metadata,
        stripped: w.stripped,
        hidden_text: w.hidden_text,
    }
}

impl<'a> Walker<'a> {
    fn children(&mut self, el: ElementRef<'a>) {
        for child in el.children() {
            match child.value() {
                Node::Text(t) => {
                    if self.emitting {
                        let (clean, removed) = strip_invisible(t);
                        self.stripped.invisible_chars += removed;
                        self.inline.push(Inline::Text(clean));
                    }
                }
                Node::Element(_) => {
                    if let Some(ce) = ElementRef::wrap(child) {
                        self.element(ce);
                    }
                }
                _ => {}
            }
        }
    }

    fn element(&mut self, el: ElementRef<'a>) {
        let name = el.value().name();
        if NON_VISIBLE.contains(&name) {
            match name {
                "script" => self.stripped.script_elements += 1,
                "style" => self.stripped.style_elements += 1,
                "head" => {}
                _ => self.stripped.other_nonvisible_elements += 1,
            }
            return;
        }
        if let Some(reason) = hidden_reason(el) {
            let text = collapse(&el.text().collect::<String>());
            let chars = text.chars().count();
            self.stripped.hidden_elements += 1;
            self.stripped.hidden_chars += chars;
            *self
                .stripped
                .hidden_by
                .entry(reason.to_string())
                .or_insert(0) += 1;
            if chars > 0 && self.hidden_text.len() < MAX_HIDDEN_SAMPLE {
                self.hidden_text.push_str(&text);
                self.hidden_text.push('\n');
            }
            return;
        }
        let is_root = el.id() == self.root.id();
        if BOILERPLATE.contains(&name) && !is_root {
            // Not emitted, but still walked so hidden content inside is counted and scanned.
            self.stripped.boilerplate_elements += 1;
            self.flush();
            let was = self.emitting;
            self.emitting = false;
            self.children(el);
            self.inline.clear();
            self.emitting = was;
            return;
        }
        if is_root {
            self.flush();
            self.emitting = true;
        }
        match name {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                self.children(el);
                let text = inline_text(&std::mem::take(&mut self.inline), false);
                if self.emitting && !text.is_empty() {
                    let level = name.as_bytes()[1] - b'0';
                    self.headings.push(Heading {
                        level,
                        text: text.clone(),
                    });
                    self.blocks.push(Block::Heading(level, text));
                }
            }
            "br" => self.inline.push(Inline::Break),
            "hr" => self.flush(),
            "ul" | "ol" => {
                self.flush();
                self.lists.push((name == "ol").then_some(0));
                self.children(el);
                self.flush();
                self.lists.pop();
            }
            "li" => {
                self.flush();
                let depth = self.lists.len().saturating_sub(1);
                let marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{n}.")
                    }
                    _ => "-".to_string(),
                };
                self.kinds.push(Kind::Item {
                    depth,
                    marker,
                    used: false,
                });
                self.children(el);
                self.flush();
                self.kinds.pop();
            }
            "blockquote" => {
                self.flush();
                self.kinds.push(Kind::Quote);
                self.children(el);
                self.flush();
                self.kinds.pop();
            }
            "pre" => {
                self.flush();
                let (raw, removed) = strip_invisible(&el.text().collect::<String>());
                self.stripped.invisible_chars += removed;
                let raw = raw.trim_matches('\n').to_string();
                if self.emitting && !raw.trim().is_empty() {
                    self.blocks.push(Block::Pre(raw));
                }
            }
            "td" | "th" => {
                self.children(el);
                self.inline.push(Inline::Text(" | ".to_string()));
            }
            "a" => self.anchor(el),
            "img" | "picture" | "video" | "audio" | "map" | "area" | "track" | "source" => {}
            "p" | "div" | "section" | "article" | "main" | "body" | "html" | "header"
            | "figure" | "figcaption" | "details" | "summary" | "dl" | "dt" | "dd" | "address"
            | "fieldset" | "form" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "caption"
            | "center" | "hgroup" | "legend" | "label" => {
                self.flush();
                self.children(el);
                self.flush();
            }
            _ => self.children(el),
        }
        if is_root {
            self.flush();
            self.emitting = false;
        }
    }

    fn anchor(&mut self, el: ElementRef<'a>) {
        if self.link_depth > 0 {
            self.children(el);
            return;
        }
        let saved = std::mem::take(&mut self.inline);
        self.link_depth += 1;
        self.children(el);
        self.link_depth -= 1;
        let text = inline_text(&std::mem::replace(&mut self.inline, saved), false);
        if !self.emitting {
            return;
        }
        let resolved = el
            .value()
            .attr("href")
            .and_then(|h| self.base.join(h.trim()).ok())
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .map(|u| u.to_string());
        match resolved {
            Some(url) => {
                if self.links.len() < MAX_LINKS && self.seen_links.insert(url.clone()) {
                    self.links.push(Link {
                        text: text.clone(),
                        url: url.clone(),
                    });
                }
                self.inline.push(Inline::Link { text, url });
            }
            // javascript:, mailto:, data: and unparsable targets are dropped; the visible text stays.
            None => self.inline.push(Inline::Text(text)),
        }
    }

    /// Close the current paragraph-like block. A no-op inside a link, so block
    /// markup nested in an anchor stays part of the link text.
    fn flush(&mut self) {
        if self.link_depth > 0 {
            return;
        }
        let inlines = std::mem::take(&mut self.inline);
        if !self.emitting || inline_text(&inlines, false).is_empty() {
            return;
        }
        let block = match self.kinds.last_mut() {
            Some(Kind::Item {
                depth,
                marker,
                used,
            }) if !*used => {
                *used = true;
                Block::Item {
                    depth: *depth,
                    marker: marker.clone(),
                    inlines,
                }
            }
            Some(Kind::Quote) => Block::Quote(inlines),
            _ => Block::Para(inlines),
        };
        self.blocks.push(block);
    }
}

/// Why an element is hidden from a human reader, if it is.
fn hidden_reason(el: ElementRef) -> Option<&'static str> {
    let e = el.value();
    if e.attr("hidden").is_some() {
        return Some("hidden attribute");
    }
    if e.attr("aria-hidden")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
    {
        return Some("aria-hidden");
    }
    if let Some(style) = e.attr("style")
        && let Some(reason) = style_hides(style)
    {
        return Some(reason);
    }
    if let Some(class) = e.attr("class")
        && class
            .split_ascii_whitespace()
            .any(|c| HIDDEN_CLASSES.iter().any(|h| c.eq_ignore_ascii_case(h)))
    {
        return Some("hiding class");
    }
    None
}

fn leading_number(v: &str) -> Option<f64> {
    let v = v.trim();
    let end = v
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || (*i == 0 && (*c == '-' || *c == '+'))))
        .map_or(v.len(), |(i, _)| i);
    v[..end].parse::<f64>().ok()
}

/// Inline style declarations that make an element invisible.
pub(crate) fn style_hides(style: &str) -> Option<&'static str> {
    let lower = style.to_ascii_lowercase();
    let mut decls: BTreeMap<String, String> = BTreeMap::new();
    for d in lower.split(';') {
        if let Some((k, v)) = d.split_once(':') {
            let v = v.replace("!important", "");
            decls.insert(
                k.trim().to_string(),
                v.split_whitespace().collect::<Vec<_>>().join(" "),
            );
        }
    }
    let get = |k: &str| decls.get(k).map(String::as_str);
    let zero = |k: &str| get(k).and_then(leading_number).is_some_and(|n| n == 0.0);
    let far_negative = |k: &str| get(k).and_then(leading_number).is_some_and(|n| n <= -999.0);

    if get("display") == Some("none") {
        return Some("display:none");
    }
    if matches!(get("visibility"), Some("hidden" | "collapse")) {
        return Some("visibility:hidden");
    }
    if zero("opacity") {
        return Some("opacity:0");
    }
    if zero("font-size") {
        return Some("font-size:0");
    }
    let clipped = ["overflow", "overflow-x", "overflow-y"]
        .iter()
        .any(|k| get(k).is_some_and(|v| v.contains("hidden") || v.contains("clip")));
    if (zero("width") && zero("height"))
        || (clipped
            && ["width", "height", "max-width", "max-height"]
                .iter()
                .any(|k| zero(k)))
    {
        return Some("zero size");
    }
    if get("clip").is_some_and(|v| v.replace(' ', "").starts_with("rect(0"))
        || get("clip-path").is_some_and(|v| {
            v.replace(' ', "").starts_with("inset(100%")
                || v.replace(' ', "").starts_with("inset(50%")
        })
    {
        return Some("clipped");
    }
    let positioned = matches!(get("position"), Some("absolute" | "fixed"));
    if far_negative("text-indent")
        || (positioned
            && [
                "left",
                "top",
                "right",
                "bottom",
                "margin-left",
                "margin-top",
            ]
            .iter()
            .any(|k| far_negative(k)))
    {
        return Some("off-screen");
    }
    if get("color") == Some("transparent") {
        return Some("transparent text");
    }
    None
}

/// Remove characters that render as nothing but can carry text past a reader:
/// zero-width and bidirectional controls, and the Unicode tag block.
pub(crate) fn strip_invisible(s: &str) -> (String, usize) {
    let mut removed = 0usize;
    let out: String = s
        .chars()
        .filter(|c| {
            let invisible = matches!(*c,
                '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}' | '\u{00AD}' | '\u{E0000}'..='\u{E007F}');
            if invisible {
                removed += 1;
            }
            !invisible
        })
        .collect();
    (out, removed)
}

/// Collapse all whitespace runs to single spaces and trim.
pub(crate) fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn inline_text(inlines: &[Inline], markdown: bool) -> String {
    // Only <br> breaks a line; newlines in the source are ordinary whitespace.
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) => line.push_str(t),
            Inline::Break => lines.push(std::mem::take(&mut line)),
            Inline::Link { text, url } => {
                if !markdown {
                    line.push_str(text);
                } else if text.is_empty() || text == url {
                    line.push_str(&format!("<{url}>"));
                } else {
                    line.push_str(&format!(
                        "[{}]({url})",
                        text.replace('[', "(").replace(']', ")")
                    ));
                }
            }
        }
    }
    lines.push(line);
    let lines: Vec<String> = lines
        .iter()
        .map(|l| collapse(l))
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n").trim_end_matches(" |").trim().to_string()
}

fn render(blocks: &[Block], markdown: bool) -> String {
    let mut out = String::new();
    let mut prev_item = false;
    for b in blocks {
        let is_item = matches!(b, Block::Item { .. });
        if !out.is_empty() {
            out.push_str(if is_item && prev_item { "\n" } else { "\n\n" });
        }
        prev_item = is_item;
        match b {
            Block::Heading(level, text) => {
                if markdown {
                    out.push_str(&"#".repeat(usize::from(*level)));
                    out.push(' ');
                }
                out.push_str(text);
            }
            Block::Para(inl) => out.push_str(&inline_text(inl, markdown)),
            Block::Item {
                depth,
                marker,
                inlines,
            } => {
                out.push_str(&"  ".repeat(*depth));
                out.push_str(marker);
                out.push(' ');
                out.push_str(&inline_text(inlines, markdown).replace('\n', " "));
            }
            Block::Quote(inl) => {
                for (i, line) in inline_text(inl, markdown).lines().enumerate() {
                    if i > 0 {
                        out.push('\n');
                    }
                    out.push_str("> ");
                    out.push_str(line);
                }
            }
            Block::Pre(raw) => {
                if markdown {
                    out.push_str("```\n");
                    out.push_str(raw);
                    out.push_str("\n```");
                } else {
                    out.push_str(raw);
                }
            }
        }
    }
    out
}
