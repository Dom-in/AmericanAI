//! Links to web pages (`<a target="_blank">` in the front end) open in the
//! person's own browser. Without this handler the web view drops the click.
//!
//! The app never opens a second web view for a page it does not own.

use tauri::webview::NewWindowResponse;

/// Hand a web page to the system browser; anything that is not `https` is
/// refused. Never opens a window inside the app.
pub fn open<R: tauri::Runtime>(url: &tauri::Url) -> NewWindowResponse<R> {
    if !is_web_page(url) {
        tracing::warn!(scheme = url.scheme(), "refused to open a link");
    } else if let Err(e) = aai_oauth::open_in_browser(url.as_str()) {
        // No address in the log: it can carry what the person was looking at.
        tracing::error!(error = %e, "a link could not be opened in the browser");
    }
    NewWindowResponse::Deny
}

fn is_web_page(url: &tauri::Url) -> bool {
    url.scheme() == "https"
}

#[cfg(test)]
mod tests {
    use super::is_web_page;

    #[test]
    fn only_https_pages_leave_the_app() {
        let check = |address: &str| is_web_page(&address.parse().unwrap());
        assert!(check("https://github.com/Dom-in/AmericanAI"));
        for refused in [
            "about:blank",
            "http://localhost:8080/",
            "http://tauri.localhost/settings",
            "file:///C:/Windows/System32/calc.exe",
            "ms-settings:privacy",
            "javascript:alert(1)",
        ] {
            assert!(!check(refused), "{refused}");
        }
    }
}
