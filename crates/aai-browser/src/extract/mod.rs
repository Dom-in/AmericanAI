//! Turning fetched bytes into a [`WebDocument`].

mod chunk;
mod html;

pub use chunk::{Chunk, chunk_markdown, estimate_tokens};

use crate::document::{DocumentKind, Trust, WebDocument};
use crate::fetch::FetchedResponse;
use crate::injection::{self, WarningLocation};
use crate::{BrowserError, BrowserResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heading {
    pub level: u8,
    pub text: String,
}

/// A link found in the main content. `url` is absolute and http(s).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub text: String,
    pub url: String,
}

/// What was removed from the page before it became a document.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrippedReport {
    /// Elements removed because a reader would not see them.
    pub hidden_elements: u32,
    /// Characters of text inside those elements.
    pub hidden_chars: usize,
    /// Count of hidden elements per detection reason (`display:none`, `aria-hidden`, ...).
    pub hidden_by: BTreeMap<String, u32>,
    pub comments: u32,
    pub comment_chars: usize,
    pub script_elements: u32,
    pub style_elements: u32,
    /// noscript, template, iframe, object, embed, svg, canvas and form controls.
    pub other_nonvisible_elements: u32,
    /// nav, aside and footer elements left out of the main content.
    pub boilerplate_elements: u32,
    /// Zero-width, bidirectional-control and Unicode tag characters removed from visible text.
    pub invisible_chars: usize,
    /// Element used as the main content: `main`, `article` or `body`. Empty for non-HTML.
    pub content_root: String,
}

/// Decode body bytes. UTF-8 is assumed unless the declared charset is a
/// single-byte Latin one. Returns the text and whether invalid sequences were replaced.
fn decode(body: &[u8], charset: Option<&str>) -> (String, bool) {
    match charset {
        Some("iso-8859-1" | "latin1" | "us-ascii" | "ascii") => {
            (body.iter().map(|b| char::from(*b)).collect(), false)
        }
        _ => {
            let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
            match String::from_utf8_lossy(body) {
                std::borrow::Cow::Borrowed(s) => (s.to_string(), false),
                std::borrow::Cow::Owned(s) => (s, true),
            }
        }
    }
}

/// Build a document from a fetched response. Pure: no network, no storage.
pub fn extract(resp: &FetchedResponse) -> BrowserResult<WebDocument> {
    let prov = &resp.provenance;
    let final_url = Url::parse(&prov.final_url).map_err(|e| BrowserError::InvalidUrl {
        url: prov.final_url.clone(),
        message: e.to_string(),
    })?;
    let (decoded, lossy) = decode(&resp.body, prov.charset.as_deref());
    let mime = prov.content_type.as_str();
    let header_language = resp
        .content_language
        .as_ref()
        .and_then(|l| l.split(',').next())
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty());

    let mut doc = WebDocument {
        provenance: prov.clone(),
        trust: Trust::Untrusted,
        kind: DocumentKind::PlainText,
        title: None,
        language: header_language,
        text: String::new(),
        markdown: String::new(),
        headings: Vec::new(),
        links: Vec::new(),
        metadata: BTreeMap::new(),
        stripped: StrippedReport::default(),
        lossy_decoding: lossy,
        warnings: Vec::new(),
    };
    let mut hidden_text = String::new();

    if mime == "text/html" || mime == "application/xhtml+xml" {
        let x = html::extract_html(&decoded, &final_url);
        doc.kind = DocumentKind::Html;
        doc.title = x.title;
        doc.language = x.language.or(doc.language);
        doc.text = x.text;
        doc.markdown = x.markdown;
        doc.headings = x.headings;
        doc.links = x.links;
        doc.metadata = x.metadata;
        doc.stripped = x.stripped;
        hidden_text = x.hidden_text;
    } else if mime == "application/json" || mime.ends_with("+json") {
        match serde_json::from_str::<serde_json::Value>(&decoded) {
            Ok(value) => {
                let pretty = serde_json::to_string_pretty(&value)
                    .map_err(|e| BrowserError::Extract(e.to_string()))?;
                doc.kind = DocumentKind::Json;
                doc.markdown = format!("```json\n{pretty}\n```");
                doc.text = pretty;
            }
            // A body cut at the size limit cannot parse; keep it as text rather than lose it.
            Err(_) if prov.truncated => plain(&mut doc, &decoded),
            Err(e) => {
                return Err(BrowserError::Extract(format!(
                    "invalid JSON from {}: {e}",
                    prov.final_url
                )));
            }
        }
    } else {
        plain(&mut doc, &decoded);
    }

    let mut warnings = injection::scan(&doc.text, WarningLocation::VisibleText);
    if let Some(t) = &doc.title {
        warnings.extend(injection::scan(t, WarningLocation::Title));
    }
    let meta: String = doc
        .metadata
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    warnings.extend(injection::scan(&meta, WarningLocation::Metadata));
    warnings.extend(injection::scan(&hidden_text, WarningLocation::HiddenText));
    warnings.truncate(injection::MAX_WARNINGS);
    doc.warnings = warnings;
    Ok(doc)
}

fn plain(doc: &mut WebDocument, decoded: &str) {
    let (clean, removed) = html::strip_invisible(decoded);
    doc.stripped.invisible_chars = removed;
    doc.kind = DocumentKind::PlainText;
    doc.text = clean.replace("\r\n", "\n").trim().to_string();
    doc.markdown = doc.text.clone();
}

#[cfg(test)]
pub(crate) mod testutil {
    use crate::fetch::FetchedResponse;
    use crate::provenance::{CacheStatus, Provenance, RobotsOutcome};
    use crate::types::sha256_hex;

    pub(crate) fn response(url: &str, content_type: &str, body: &str) -> FetchedResponse {
        FetchedResponse {
            provenance: Provenance {
                requested_url: url.to_string(),
                final_url: url.to_string(),
                redirect_chain: vec![],
                fetched_at: crate::types::now(),
                status: 200,
                content_hash: sha256_hex(body.as_bytes()),
                content_type: content_type.to_string(),
                charset: None,
                cache: CacheStatus::Miss,
                cache_hit: false,
                truncated: false,
                bytes: body.len() as u64,
                robots: RobotsOutcome::Allowed,
            },
            body: body.as_bytes().to_vec(),
            content_language: None,
        }
    }
}

#[cfg(test)]
mod tests;
