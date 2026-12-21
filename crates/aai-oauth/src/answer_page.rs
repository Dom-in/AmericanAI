//! What the browser tab shows when the person comes back from the sign-in page.

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

const STYLE: &str = include_str!("answer_page.css");
/// The app's own mark, the same drawing as apps/desktop/public/favicon.svg.
const MARK: &str = r##"<svg viewBox="64 64 896 896" aria-hidden="true"><rect x="64" y="64" width="896" height="896" rx="200" fill="#11254d"/><path d="M250 742 L512 250 L774 742" fill="none" stroke="#fff" stroke-width="92" stroke-miterlimit="8"/><path d="M402 742 L512 536 L622 742" fill="none" stroke="#e5484d" stroke-width="76" stroke-miterlimit="8"/></svg>"##;

/// The words on that page, in the person's language. Shown as text, never as
/// HTML. They must not say that the sign-in worked: at this point the code has
/// not been exchanged yet.
#[derive(Debug, Clone)]
pub struct AnswerPage {
    pub title: String,
    pub text: String,
}

impl Default for AnswerPage {
    fn default() -> Self {
        Self {
            title: "Go back to AmericanAI".into(),
            text: "AmericanAI received the answer. You can close this tab and see the result in the app.".into(),
        }
    }
}

impl AnswerPage {
    /// The whole page. It loads nothing: style and mark are inside it.
    pub(crate) fn html(&self) -> String {
        let (title, text) = (escape(&self.title), escape(&self.text));
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width\"><title>{title}</title>\
             <style>{STYLE}</style></head>\
             <body><main>{MARK}<h1>{title}</h1><p>{text}</p></main></body></html>"
        )
    }

    /// Allows exactly our one style block and nothing else.
    pub(crate) fn policy() -> String {
        let hash = STANDARD.encode(Sha256::digest(STYLE.as_bytes()));
        format!(
            "default-src 'none'; style-src 'sha256-{hash}'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        )
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
