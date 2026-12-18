//! Transports.
//!
//! The protocol above this layer only needs framed, ordered, bidirectional
//! delivery plus two facts established by the transport itself: the peer's
//! static public key (authenticated, not merely claimed) and a channel-binding
//! value unique to this secure channel. Everything else - pairing, grants,
//! leases - is transport independent.
//!
//! * [`memory`]: an in-process duplex for deterministic protocol tests.
//! * [`noise`]: Noise XX over TCP, the real transport for LAN / VPN / internet.

pub mod memory;
pub mod noise;

use crate::error::BridgeResult;
use crate::identity::PublicKey;
use async_trait::async_trait;

/// Channel-binding value: both ends of one secure channel see the same bytes,
/// and no other channel does. Pairing proofs are computed over it, so a proof
/// relayed by a man in the middle (who necessarily has two channels) is void.
pub type ChannelBinding = [u8; 32];

/// An established, mutually authenticated connection.
pub trait Connection: Send {
    /// The peer's static public key as proven by the transport handshake.
    fn peer_key(&self) -> PublicKey;
    fn channel_binding(&self) -> ChannelBinding;
    /// Network address or similar, for logs only.
    fn remote_description(&self) -> String;
    fn split(self: Box<Self>) -> (Box<dyn FrameSink>, Box<dyn FrameSource>);
}

/// Sending half. `send` resolves when the frame has been handed to the
/// transport, which is where backpressure comes from: a peer that does not read
/// makes `send` wait (and eventually time out).
#[async_trait]
pub trait FrameSink: Send {
    async fn send(&mut self, frame: &[u8]) -> BridgeResult<()>;
    /// Flush and close. Idempotent.
    async fn close(&mut self);
}

/// Receiving half. `Ok(None)` is an orderly end of stream.
#[async_trait]
pub trait FrameSource: Send {
    async fn recv(&mut self) -> BridgeResult<Option<Vec<u8>>>;
}

/// How a node reaches its hub. Called again for every reconnection attempt.
#[async_trait]
pub trait Dialer: Send + Sync {
    async fn dial(&self) -> BridgeResult<Box<dyn Connection>>;
}

/// How a hub receives connections.
#[async_trait]
pub trait Listener: Send + Sync {
    /// Next connection whose transport handshake completed. `Ok(None)` when the
    /// listener has been shut down.
    async fn accept(&self) -> BridgeResult<Option<Box<dyn Connection>>>;
}
