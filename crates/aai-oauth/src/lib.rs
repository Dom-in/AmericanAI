//! Building blocks for signing in through the system browser (OAuth 2.1
//! authorisation code flow for a desktop application, RFC 8252).
//!
//! The order is always the same:
//!
//! 1. [`Pkce::new`] and [`State::new`];
//! 2. [`LoopbackReturn::bind`], which gives the `redirect_uri`;
//! 3. build the authorisation address and open it with [`open_in_browser`];
//! 4. [`LoopbackReturn::wait`] for the answer that carries our `state`;
//! 5. [`Callback::into_code`], which checks who answered (RFC 9207) before
//!    the code or an error text is used;
//! 6. send the code and [`Pkce::verifier`] to the token address.
//!
//! The crate knows no provider, makes no request and stores nothing. Tokens
//! belong in the operating system's credential store, kept by the caller.

mod answer_page;
mod browser;
mod loopback;
mod pkce;

pub use answer_page::AnswerPage;
pub use browser::open_in_browser;
pub use loopback::{Callback, LoopbackReturn};
pub use pkce::{Pkce, State};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum OAuthError {
    #[error("random source: {0}")]
    Random(String),
    #[error("the return address on this computer could not be opened: {0}")]
    Bind(std::io::Error),
    #[error("{0}")]
    Invalid(&'static str),
    #[error("the sign-in was not finished in time")]
    TimedOut,
    /// The answer does not come from the service that was asked. Nothing the
    /// answer said may be shown or used.
    #[error("the answer came from a different sign-in service and was refused")]
    WrongIssuer,
    /// The service refused. `code` is restricted to the characters RFC 6749
    /// allows; `description` is text from the service: untrusted.
    #[error("the sign-in service refused: {code}")]
    Refused {
        code: String,
        description: Option<String>,
    },
    #[error("the browser could not be opened: {0}")]
    Browser(String),
}
