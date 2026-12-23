//! What the app's windows may load, and where links to other places go.
//!
//! A window shows the app's own pages and nothing else. A link to a web page
//! (`<a target="_blank">`, or one that forgot the target) opens in the person's
//! own browser; without a handler the web view drops the click.
//!
//! No address is ever logged: it can carry what the person was looking at.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use tauri::webview::NewWindowResponse;
use tauri::{Manager, Runtime, Url, WebviewWindowBuilder};

/// Where the pages inside the program are served. `useHttpsScheme` is off in
/// `tauri.conf.json`; a test below watches that.
const OWN_ADDRESS: &str = if cfg!(windows) {
    "http://tauri.localhost/"
} else {
    "tauri://localhost/"
};

/// A person does not click faster than this; a script gone wrong does.
const BETWEEN_PAGES: Duration = Duration::from_secs(1);

static LIMIT: Mutex<Limit> = Mutex::new(Limit::new());

/// Every window of the app is built through this.
pub fn guard<'a, R: Runtime, M: Manager<R>>(
    window: WebviewWindowBuilder<'a, R, M>,
    config: &tauri::Config,
) -> WebviewWindowBuilder<'a, R, M> {
    let own = own_addresses(config.build.dev_url.as_ref(), cfg!(debug_assertions));
    window
        .on_navigation(move |url| {
            let stays = is_own(url, &own);
            if !stays {
                leave(url);
            }
            stays
        })
        .on_new_window(|url, _| {
            leave(&url);
            NewWindowResponse::Deny
        })
}

/// The development server counts only in a debug build: in a release, whatever
/// listens on that port is not ours.
fn own_addresses(dev_server: Option<&Url>, debug: bool) -> Vec<Url> {
    let mut own: Vec<Url> = OWN_ADDRESS.parse().into_iter().collect();
    own.extend(dev_server.filter(|_| debug).cloned());
    own
}

/// Compared part by part: `Url::origin` never matches for `tauri://`.
fn is_own(url: &Url, own: &[Url]) -> bool {
    url.username().is_empty()
        && url.password().is_none()
        && own.iter().any(|o| {
            url.scheme() == o.scheme()
                && url.host_str() == o.host_str()
                && url.port_or_known_default() == o.port_or_known_default()
        })
}

/// Hand a web page to the system browser; anything that is not `https` is
/// refused, and so is a page right after another one.
fn leave(url: &Url) {
    if !is_web_page(url) {
        tracing::warn!(scheme = url.scheme(), "refused to open a link");
        return;
    }
    let decision = LIMIT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .ask(Instant::now());
    match decision {
        Decision::Open => {
            if let Err(e) = aai_oauth::open_in_browser(url.as_str()) {
                tracing::error!(error = %e, "a link could not be opened in the browser");
            }
        }
        Decision::FirstDrop => {
            tracing::warn!("dropped a link: another page was opened less than a second ago");
        }
        Decision::Drop => {}
    }
}

fn is_web_page(url: &Url) -> bool {
    url.scheme() == "https"
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Open,
    /// Dropped, and the first since the last opened page: the one to log, so
    /// that a runaway script does not fill the log either.
    FirstDrop,
    Drop,
}

/// At most one page per [`BETWEEN_PAGES`], for all windows together.
struct Limit {
    last_opened: Option<Instant>,
    dropped: bool,
}

impl Limit {
    const fn new() -> Self {
        Self {
            last_opened: None,
            dropped: false,
        }
    }

    fn ask(&mut self, now: Instant) -> Decision {
        let too_soon = self
            .last_opened
            .is_some_and(|last| now.saturating_duration_since(last) < BETWEEN_PAGES);
        if !too_soon {
            self.last_opened = Some(now);
            self.dropped = false;
            Decision::Open
        } else if self.dropped {
            Decision::Drop
        } else {
            self.dropped = true;
            Decision::FirstDrop
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stays(address: &str, debug: bool) -> bool {
        let dev: Url = "http://localhost:1420".parse().unwrap();
        is_own(&address.parse().unwrap(), &own_addresses(Some(&dev), debug))
    }

    #[test]
    fn both_windows_load_their_own_pages() {
        for page in [
            "",
            "index.html",
            "recovery.html",
            "index.html?a=b#/settings",
        ] {
            assert!(stays(&format!("{OWN_ADDRESS}{page}"), false), "{page}");
        }
    }

    #[test]
    fn nothing_else_loads_in_the_app() {
        for other in [
            "https://github.com/Domin-Studio/RivoBot",
            "https://tauri.localhost/",
            "http://tauri.localhost:8080/",
            "http://tauri.localhost.example.com/",
            "http://user@tauri.localhost/",
            "http://localhost/",
            "http://127.0.0.1:1420/",
            "http://ipc.localhost/",
            "file:///C:/Windows/System32/calc.exe",
            "data:text/html,hello",
            "javascript:alert(1)",
            "about:blank",
        ] {
            assert!(!stays(other, false), "release: {other}");
            assert!(!stays(other, true), "debug: {other}");
        }
    }

    #[test]
    fn only_https_pages_leave_the_app() {
        let check = |address: &str| is_web_page(&address.parse().unwrap());
        assert!(check("https://github.com/Domin-Studio/RivoBot"));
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

    #[test]
    fn the_development_server_counts_only_in_debug_builds() {
        assert!(stays("http://localhost:1420/recovery.html", true));
        assert!(!stays("http://localhost:1420/recovery.html", false));
    }

    #[test]
    fn the_configuration_still_serves_the_address_we_allow() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        for window in config["app"]["windows"].as_array().unwrap() {
            assert_ne!(window["useHttpsScheme"], true);
            assert!(window["url"].is_null(), "a window starts at another page");
        }
        assert_eq!(config["build"]["frontendDist"], "../dist");
        assert_eq!(config["build"]["devUrl"], "http://localhost:1420");
    }

    #[test]
    fn one_page_a_second_and_one_log_line_for_the_rest() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut limit = Limit::new();
        assert_eq!(limit.ask(at(0)), Decision::Open);
        assert_eq!(limit.ask(at(0)), Decision::FirstDrop);
        assert_eq!(limit.ask(at(999)), Decision::Drop);
        // Dropped links do not push the next allowed one further away.
        assert_eq!(limit.ask(at(1000)), Decision::Open);
        assert_eq!(limit.ask(at(1500)), Decision::FirstDrop);
        assert_eq!(limit.ask(at(9000)), Decision::Open);
    }
}
