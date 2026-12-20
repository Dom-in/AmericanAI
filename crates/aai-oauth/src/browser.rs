//! Opening the sign-in page in the person's own browser. Never an embedded
//! web view: the person must see the real address, and we must not be able to
//! see what they type (RFC 8252, section 8.12).

use crate::OAuthError;

/// `https` anywhere, or `http` on this computer (local servers, tests), with
/// no user name or password in it.
pub(crate) fn check_address(address: &str) -> Result<url::Url, OAuthError> {
    const REFUSED: OAuthError = OAuthError::Invalid("only https sign-in pages are opened");
    let url = url::Url::parse(address).map_err(|_| REFUSED)?;
    let loopback = match url.host() {
        Some(url::Host::Domain(d)) => d == "localhost",
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => return Err(REFUSED),
    };
    let allowed = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    if !allowed || !url.username().is_empty() || url.password().is_some() {
        return Err(REFUSED);
    }
    Ok(url)
}

/// Hand the address to the system's default browser and return at once.
///
/// The address is passed as one argument to a system program, never through a
/// shell, and in its parsed form, so it contains no spaces or quotes.
pub fn open_in_browser(address: &str) -> Result<(), OAuthError> {
    let url = check_address(address)?;
    launch(url.as_str()).map_err(|e| OAuthError::Browser(e.to_string()))
}

#[cfg(windows)]
fn launch(url: &str) -> std::io::Result<()> {
    let root = std::env::var_os("SystemRoot")
        .ok_or_else(|| std::io::Error::other("SystemRoot is not set"))?;
    // Not explorer.exe: it opens the Documents folder instead of the page
    // when the address is long, and sign-in addresses are.
    std::process::Command::new(
        std::path::Path::new(&root)
            .join("System32")
            .join("rundll32.exe"),
    )
    .arg("url.dll,FileProtocolHandler")
    .arg(url)
    .spawn()
    .map(drop)
}

#[cfg(target_os = "macos")]
fn launch(url: &str) -> std::io::Result<()> {
    std::process::Command::new("/usr/bin/open")
        .arg(url)
        .spawn()
        .map(drop)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn launch(url: &str) -> std::io::Result<()> {
    std::process::Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_pages_are_ever_handed_to_the_system() {
        for ok in [
            "https://auth.example.com/authorize?a=b&c=d",
            "http://127.0.0.1:8080/authorize",
            "http://localhost:8080/",
            "http://[::1]:8080/",
        ] {
            assert!(check_address(ok).is_ok(), "{ok}");
        }
        for bad in [
            "http://auth.example.com/authorize",
            "http://127.0.0.1.example.com/",
            "file:///C:/Windows/System32/calc.exe",
            "ms-settings:privacy",
            "javascript:alert(1)",
            "https://user:pw@example.com/",
            "C:\\Windows\\System32\\calc.exe",
            "",
        ] {
            assert!(open_in_browser(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn quotes_and_spaces_do_not_survive_parsing() {
        let url = check_address("https://example.com/a b?x=\"y\" z").unwrap();
        assert!(!url.as_str().contains([' ', '"']));
    }
}
