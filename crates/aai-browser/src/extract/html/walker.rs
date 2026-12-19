//! The tree walk that turns parsed HTML into blocks, and the block renderer.

use super::{Heading, Link};
use scraper::{ElementRef, Node};

use super::{
    BOILERPLATE, Block, Inline, Kind, MAX_HIDDEN_SAMPLE, MAX_LINKS, NON_VISIBLE, Walker, collapse,
    hidden_reason, strip_invisible,
};

impl<'a> Walker<'a> {
    pub(super) fn children(&mut self, el: ElementRef<'a>) {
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

    pub(super) fn element(&mut self, el: ElementRef<'a>) {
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

    pub(super) fn anchor(&mut self, el: ElementRef<'a>) {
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
    pub(super) fn flush(&mut self) {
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

pub(super) fn render(blocks: &[Block], markdown: bool) -> String {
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
