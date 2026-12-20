//! The return address on this computer (RFC 8252, section 7.3).
//!
//! The listener is bound to 127.0.0.1 only, lives for one sign-in and answers
//! one path. Other programs and web pages on this computer can reach it too,
//! so a request counts only if it carries our `state`; every other request
//! gets an error page and the wait goes on, which means a stray request can
//! neither finish nor abort a sign-in.

use crate::{OAuthError, State};
use std::fmt;
use std::net::Ipv4Addr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;

/// Authorisation codes are short; nothing legitimate comes near this.
const MAX_REQUEST: usize = 16 * 1024;
/// Time one connection gets to send its request. Browsers open spare
/// connections that stay silent.
const REQUEST_TIME: Duration = Duration::from_secs(10);
/// Connections read at the same time. More wait in the system's queue.
const MAX_CONNECTIONS: usize = 16;
const MAX_VALUE: usize = 8 * 1024;

/// What the browser tab shows once the answer arrived. Plain text in the
/// person's language. It must not say that the sign-in worked: at this point
/// the code has not been exchanged yet.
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

/// A one-shot listener for the browser's return.
#[derive(Debug)]
pub struct LoopbackReturn {
    listener: TcpListener,
    path: String,
    port: u16,
}

impl LoopbackReturn {
    /// `path` starts with `/` and is matched exactly. `port`: `None` for any
    /// free one (what RFC 8252 asks services to accept); a fixed one only for
    /// services that insist.
    pub async fn bind(path: &str, port: Option<u16>) -> Result<Self, OAuthError> {
        let plain = |c: char| c.is_ascii_alphanumeric() || "/-_.".contains(c);
        if !path.starts_with('/') || !path.chars().all(plain) {
            return Err(OAuthError::Invalid(
                "the return path must start with / and be plain",
            ));
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port.unwrap_or(0)))
            .await
            .map_err(OAuthError::Bind)?;
        let port = listener.local_addr().map_err(OAuthError::Bind)?.port();
        Ok(Self {
            listener,
            path: path.to_string(),
            port,
        })
    }

    /// The `redirect_uri` to register and to send.
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}{}", self.port, self.path)
    }

    /// Wait for the answer to the sign-in that used `state`. Consumes the
    /// listener: afterwards the address is closed. Drop the future to cancel.
    pub async fn wait(
        self,
        state: &State,
        page: &AnswerPage,
        timeout: Duration,
    ) -> Result<Callback, OAuthError> {
        tokio::time::timeout(timeout, self.accept(state, page))
            .await
            .unwrap_or(Err(OAuthError::TimedOut))
    }

    async fn accept(&self, state: &State, page: &AnswerPage) -> Result<Callback, OAuthError> {
        let mut reading: JoinSet<Option<(TcpStream, String)>> = JoinSet::new();
        loop {
            tokio::select! {
                accepted = self.listener.accept(), if reading.len() < MAX_CONNECTIONS => {
                    match accepted {
                        Ok((stream, _)) => {
                            reading.spawn(async move {
                                tokio::time::timeout(REQUEST_TIME, read_head(stream)).await.ok()?
                            });
                        }
                        // One failed accept is that connection's problem; do not spin on it.
                        Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                    }
                }
                Some(read) = reading.join_next() => {
                    let Ok(Some((stream, head))) = read else { continue };
                    match self.examine(&head, state) {
                        Ok(callback) => {
                            respond(stream, "200 OK", page).await;
                            return Ok(callback);
                        }
                        Err(status) => respond(stream, status, &AnswerPage {
                            title: "Nothing to see here".into(),
                            text: "This address only receives the answer to a sign-in.".into(),
                        }).await,
                    }
                }
            }
        }
    }

    /// The answer in a request, or the status line for anything else.
    fn examine(&self, head: &str, state: &State) -> Result<Callback, &'static str> {
        const BAD: &str = "400 Bad Request";
        let mut lines = head.split("\r\n");
        let mut request = lines.next().unwrap_or_default().split(' ');
        let (Some(method), Some(target), Some(_), None) = (
            request.next(),
            request.next(),
            request.next(),
            request.next(),
        ) else {
            return Err(BAD);
        };
        // A page that points its own name at 127.0.0.1 sends that name here.
        let mut hosts = lines
            .filter_map(|l| l.split_once(':'))
            .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
            .map(|(_, value)| value.trim());
        let ours = format!("127.0.0.1:{}", self.port);
        if hosts.next() != Some(ours.as_str()) || hosts.next().is_some() {
            return Err(BAD);
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path != self.path {
            return Err("404 Not Found");
        }
        if method != "GET" {
            return Err("405 Method Not Allowed");
        }
        Callback::parse(query, state).ok_or(BAD)
    }
}

/// The answer's parameters, already tied to our `state` but not yet to the
/// service that was asked.
pub struct Callback {
    code: Option<String>,
    client_id: Option<String>,
    iss: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

impl fmt::Debug for Callback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Callback")
            .field("has_code", &self.code.is_some())
            .field("has_error", &self.error.is_some())
            .finish_non_exhaustive()
    }
}

impl Callback {
    fn parse(query: &str, state: &State) -> Option<Self> {
        let mut found = Self {
            code: None,
            client_id: None,
            iss: None,
            error: None,
            error_description: None,
        };
        let mut answered_state = None;
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            let slot = match &*name {
                "state" => &mut answered_state,
                "code" => &mut found.code,
                "client_id" => &mut found.client_id,
                "iss" => &mut found.iss,
                "error" => &mut found.error,
                "error_description" => &mut found.error_description,
                _ => continue,
            };
            // RFC 6749, section 3.1: parameters must not be repeated.
            if slot.is_some() || value.len() > MAX_VALUE {
                return None;
            }
            *slot = Some(value.into_owned());
        }
        let ours = answered_state.is_some_and(|s| state.matches(&s));
        // Exactly one of the two, or it is not an answer.
        (ours && found.code.is_some() != found.error.is_some()).then_some(found)
    }

    /// The client id a service issued during this sign-in, for services that
    /// register the application on the way (OpenAI). Untrusted until
    /// [`Callback::into_code`] has checked who answered.
    pub fn client_id(&self) -> Option<&str> {
        self.client_id.as_deref()
    }

    /// The authorisation code, after checking who answered (RFC 9207).
    ///
    /// `issuer` is the one recorded before the browser was opened;
    /// `iss_promised` is the service's
    /// `authorization_response_iss_parameter_supported`. A present `iss` is
    /// always compared, exactly as written. On a mismatch the service's error
    /// text is dropped as well.
    pub fn into_code(self, issuer: &str, iss_promised: bool) -> Result<String, OAuthError> {
        match &self.iss {
            Some(iss) if iss != issuer => return Err(OAuthError::WrongIssuer),
            None if iss_promised => return Err(OAuthError::WrongIssuer),
            _ => {}
        }
        if let Some(code) = self.code {
            return Ok(code);
        }
        let code: String = self
            .error
            .unwrap_or_default()
            .chars()
            .filter(|c| matches!(c, ' '..='~') && !matches!(c, '"' | '\\'))
            .take(100)
            .collect();
        Err(OAuthError::Refused {
            code,
            description: self
                .error_description
                .map(|d| d.chars().filter(|c| !c.is_control()).take(300).collect()),
        })
    }
}

/// Read up to the end of the headers. `None` when there is no complete,
/// reasonably sized request.
async fn read_head(mut stream: TcpStream) -> Option<(TcpStream, String)> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 || head.len() + n > MAX_REQUEST {
            return None;
        }
        head.extend_from_slice(&chunk[..n]);
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            head.truncate(end);
            return Some((stream, String::from_utf8(head).ok()?));
        }
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Best effort: whether the tab shows our page changes nothing.
async fn respond(mut stream: TcpStream, status: &str, page: &AnswerPage) {
    let (title, text) = (escape(&page.title), escape(&page.text));
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{title}</title></head>\
         <body><h1>{title}</h1><p>{text}</p></body></html>"
    );
    // no-referrer and no-store keep the code in this address out of other pages and the cache.
    let reply = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         Content-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let send = async {
        stream.write_all(reply.as_bytes()).await?;
        stream.shutdown().await
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), send).await;
}
