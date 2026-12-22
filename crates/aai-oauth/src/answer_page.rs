//! What the browser tab shows when the person comes back from the sign-in page.

use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

const STYLE: &str = include_str!("answer_page.css");
/// The app's own mark, the same drawing as apps/desktop/public/favicon.svg.
const MARK: &str = r##"<svg viewBox="64 64 896 896" aria-hidden="true"><rect x="64" y="64" width="896" height="896" rx="200" fill="#12324a"/><rect x="482" y="236" width="60" height="120" rx="30" fill="#fff"/><circle cx="512" cy="220" r="62" fill="#ff8a3d"/><rect x="212" y="336" width="600" height="440" rx="150" fill="#fff"/><circle cx="398" cy="548" r="84" fill="#12324a"/><circle cx="626" cy="548" r="84" fill="#12324a"/></svg>"##;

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
            title: "Go back to RivoBot".into(),
            text:
                "RivoBot received the answer. You can close this tab and see the result in the app."
                    .into(),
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
