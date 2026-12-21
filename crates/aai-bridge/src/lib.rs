//! # AmericanAI Bridge
//!
//! Lets one installation that owns the organisation database (the **hub**)
//! cooperate with other installations (**nodes**): leased task execution,
//! remote inference, resource reports, log viewing and file transfer.
//!
//! The Bridge is not a remote shell. A peer can only ask for the fixed set of
//! operations in [`protocol::Message`], each one is checked against the
//! per-peer [`grants::GrantSet`] *on the receiving side*, and the only code
//! that ever runs on behalf of a peer is what the embedding application
//! supplies through [`app::TaskExecutor`] and [`app::InferenceBackend`].
//!
//! ## Layers
//!
//! | Layer | Module | Responsibility |
//! |-------|--------|----------------|
//! | Transport | [`transport`] | Framed, ordered delivery; proves the peer's static key; yields a channel binding. [`transport::noise`] is Noise XX over TCP, [`transport::memory`] an in-process duplex for tests. |
//! | Wire protocol | [`protocol`] | Versioned JSON messages, size limits, version negotiation. |
//! | Identity and pairing | [`identity`], [`pairing`], [`peers`] | Device key pair (private half in a [`identity::KeyStore`], never the database), one-time pairing tickets, the paired-peer table. |
//! | Authorisation | [`grants`] | What a paired peer may ask for. Default: resource reports only. |
//! | Session | [`hub`], [`node`] | Hello, heartbeats, reconnection with [`backoff`], reconciliation of leases after a reconnect. |
//! | Work | [`lease`], [`held`], [`app`], [`files`], [`resources`] | Fenced task leases, inference streams, resource snapshots, confined file transfer. |
//! | Audit | [`audit`] | Every pairing, grant change, refusal, lease decision and file transfer. |
//!
//! ## Security model in brief
//!
//! * Both ends authenticate with pinned X25519 static keys inside a Noise XX
//!   handshake; all traffic after it is ChaCha20-Poly1305 encrypted.
//! * A new device becomes a peer only through a one-time, short-lived ticket
//!   created by the hub operator. Both sides prove knowledge of the ticket's
//!   secret with an HMAC bound to the secure channel and to both keys, so a
//!   relayed proof is useless.
//! * Unknown and revoked keys are rejected before any other message is read.
//! * Frames are capped ([`protocol::MAX_FRAME_BYTES`]), every read and write
//!   has a timeout, and outbound queues are bounded.
//! * A task result is applied only if it carries the fencing token of the
//!   lease that is current *at the moment of the write*; see [`lease`].
//!
//! ## Using it
//!
//! Hub: [`hub::BridgeHub::builder`], then [`hub::BridgeHub::serve`] with a
//! [`transport::Listener`]. Node: [`node::BridgeNode::builder`], pair once with
//! [`node::BridgeNode::pair`], then [`node::BridgeNode::run`] with a
//! [`transport::Dialer`]. Time comes from a [`clock::Clock`], so every
//! timeout-driven behaviour can be tested without sleeping.
//!
//! The crate README records the design decisions and their trade-offs.

pub mod app;
pub mod audit;
pub mod backoff;
pub mod clock;
pub mod error;
pub mod files;
pub mod grants;
pub mod held;
pub mod hub;
pub mod identity;
pub mod lease;
mod link;
pub mod net;
pub mod node;
pub mod pairing;
pub mod peers;
pub mod protocol;
pub mod resources;
pub mod transport;

pub use error::{BridgeError, BridgeResult};
pub use link::{InferenceEvent, InferenceStream};
