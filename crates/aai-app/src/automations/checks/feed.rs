//! Reading the entries of an RSS or Atom feed.
//!
//! Feeds in the wild are often not well-formed XML, and a feed longer than a
//! check reads is cut in the middle. So this looks for whole entries and
//! leaves everything else alone. Nothing here is trusted: the text ends up,
//! fenced, in front of an employee.

/// Longest title, link and summary kept of one entry, in characters.
const MAX_TITLE: usize = 200;
const MAX_LINK: usize = 500;
const MAX_SUMMARY: usize = 600;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Entry {
    /// What tells this entry from the others.
    pub id: String,
    pub title: String,
    pub link: Option<String>,
    pub summary: String,
}

/// The entries of `text`, or `None` when it is not a feed at all. A feed
/// without entries is an empty list.
pub(super) fn entries(text: &str) -> Option<Vec<Entry>> {
    let root = root_name(text)?;
    let element = match root.as_str() {
        "rss" | "rdf:rdf" => "item",
        "feed" => "entry",
        _ => return None,
    };
    Some(
        elements(text, element)
            .into_iter()
            .filter_map(entry)
            .collect(),
    )
}

/// The name of the outermost element, lower-cased.
fn root_name(text: &str) -> Option<String> {
    let mut rest = text.trim_start_matches(['\u{feff}', ' ', '\t', '\r', '\n']);
    loop {
        rest = rest.trim_start();
        if let Some(r) = rest.strip_prefix("<?") {
            rest = r.split_once("?>")?.1;
        } else if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.split_once("-->")?.1;
        } else if let Some(r) = rest.strip_prefix("<!") {
            rest = r.split_once('>')?.1;
        } else {
            break;
        }
    }
    let name = rest.strip_prefix('<')?;
    let end = name.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
    Some(name[..end].to_ascii_lowercase())
}

/// Every whole `<name …>…</name>`: its attributes and what is inside.
fn elements<'a>(text: &'a str, name: &str) -> Vec<(&'a str, &'a str)> {
    let open = format!("<{name}");
    let close = format!("</{name}>");
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(&open) {
        let after = &rest[at + open.len()..];
        // `<items>` is not `<item>`.
        if !after.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            rest = after;
            continue;
        }
        let Some((attributes, body)) = after.split_once('>') else {
            break;
        };
        if let Some(attributes) = attributes.strip_suffix('/') {
            out.push((attributes, ""));
            rest = body;
            continue;
        }
        let Some((inside, next)) = body.split_once(&close) else {
            break;
        };
        out.push((attributes, inside));
        rest = next;
    }
    out
}

fn first_text(inside: &str, names: &[&str]) -> Option<String> {
    names
        .iter()
        .flat_map(|n| elements(inside, n))
        .map(|(_, body)| plain(body))
        .find(|t| !t.is_empty())
}

fn attribute(attributes: &str, name: &str) -> Option<String> {
    for quote in ['"', '\''] {
        let key = format!("{name}={quote}");
        if let Some(at) = attributes.find(&key) {
            let value = &attributes[at + key.len()..];
            return Some(unescape(value.split_once(quote)?.0));
        }
    }
    None
}

fn entry((attributes, inside): (&str, &str)) -> Option<Entry> {
    let links = elements(inside, "link");
    let link = links
        .iter()
        // Atom: the page itself, not "edit" or an attached file.
        .filter(|(a, _)| attribute(a, "rel").is_none_or(|r| r == "alternate"))
        .find_map(|(a, body)| {
            attribute(a, "href").or_else(|| Some(plain(body)).filter(|l| !l.is_empty()))
        });
    let title = first_text(inside, &["title"]).unwrap_or_default();
    let id = first_text(inside, &["guid", "id"])
        .or_else(|| attribute(attributes, "rdf:about"))
        .or_else(|| link.clone())
        .or_else(|| Some(title.clone()).filter(|t| !t.is_empty()))?;
    Some(Entry {
        id: cut(&id, MAX_LINK),
        title: cut(&title, MAX_TITLE),
        link: link
            .filter(|l| l.starts_with("http://") || l.starts_with("https://"))
            .map(|l| cut(&l, MAX_LINK)),
        summary: cut(
            &first_text(inside, &["description", "summary", "content"]).unwrap_or_default(),
            MAX_SUMMARY,
        ),
    })
}

/// Text without mark-up, on one line. Feeds carry HTML either escaped or in
/// CDATA, so tags are removed after unescaping too.
fn plain(raw: &str) -> String {
    let raw = raw.replace("<![CDATA[", " ").replace("]]>", " ");
    let text = without_tags(&unescape(&without_tags(&raw)));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn without_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tag = &rest[at..];
        match tag.find('>') {
            // "a < b" is not a tag.
            Some(end) if tag[1..].starts_with(|c: char| c.is_alphabetic() || "/!?".contains(c)) => {
                out.push(' ');
                rest = &tag[end + 1..];
            }
            _ => {
                out.push('<');
                rest = &tag[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let known = rest
            .find(';')
            .filter(|end| *end <= 10)
            .and_then(|end| Some((entity(&rest[1..end])?, end)));
        match known {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

pub(super) fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_rss_feed_gives_its_entries() {
        let feed = r#"<?xml version="1.0"?><!-- made by hand -->
<rss version="2.0"><channel><title>News</title><items-count>2</items-count>
<item><title><![CDATA[Zażółć & <b>jaźń</b>]]></title><link>https://example.com/1?a=1&amp;b=2</link>
<guid isPermaLink="false">one</guid><description>&lt;p&gt;Hello &amp;amp; welcome&lt;/p&gt;</description></item>
<item><title>Second</title><link>https://example.com/2</link></item>
<item><title>Cut off in the mid"#;
        let got = entries(feed).unwrap();
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].id, "one");
        assert_eq!(got[0].title, "Zażółć & jaźń");
        assert_eq!(
            got[0].link.as_deref(),
            Some("https://example.com/1?a=1&b=2")
        );
        assert_eq!(got[0].summary, "Hello &amp; welcome");
        assert_eq!(got[1].id, "https://example.com/2");
    }

    #[test]
    fn an_atom_feed_gives_the_page_link() {
        let feed = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>T</title>
<entry><id>tag:1</id><title type="html">One</title><link rel="edit" href="https://example.com/edit"/>
<link rel='alternate' href='https://example.com/one'/><summary>S</summary></entry></feed>"#;
        let got = entries(feed).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "tag:1");
        assert_eq!(got[0].link.as_deref(), Some("https://example.com/one"));
    }

    #[test]
    fn a_page_is_not_a_feed_and_an_empty_feed_is_one() {
        assert_eq!(entries("Hello, world"), None);
        assert_eq!(entries("<html><item>x</item></html>"), None);
        assert_eq!(entries(""), None);
        assert_eq!(entries("<rss><channel></channel></rss>"), Some(vec![]));
    }

    #[test]
    fn strange_input_neither_panics_nor_gives_unsafe_links() {
        for text in [
            "<rss><item",
            "<rss><item>",
            "<rss <",
            "<?xml",
            "<rss><item/></rss>",
            "<rss><item>&#xFFFFFFFF;&</item></rss>",
        ] {
            let _ = entries(text);
        }
        let feed = "<rss><item><guid>1</guid><link>javascript:alert(1)</link></item></rss>";
        assert_eq!(entries(feed).unwrap()[0].link, None);
    }
}
