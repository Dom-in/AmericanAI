//! In-process transport for tests: two bounded channels.
//!
//! It models what a real secure transport guarantees - each end is told the
//! other's public key and both share a channel-binding value - without any
//! cryptography, so protocol and state-machine tests are fast and
//! deterministic. [`intercepted`] builds the topology a man in the middle would
//! have: two separate channels, hence two different bindings.

use super::{ChannelBinding, Connection, FrameSink, FrameSource};
use crate::error::{BridgeError, BridgeResult};
use crate::identity::PublicKey;
use crate::protocol::MAX_FRAME_BYTES;
use async_trait::async_trait;
use tokio::sync::mpsc;

/// Frames buffered per direction before `send` waits.
const CAPACITY: usize = 64;

pub struct MemoryConnection {
    peer_key: PublicKey,
    binding: ChannelBinding,
    tx: mpsc::Sender<Vec<u8>>,
    rx: mpsc::Receiver<Vec<u8>>,
}

/// A connected pair. The first connection belongs to the device with key `a`
/// (and therefore reports `b` as its peer), the second to `b`.
pub fn pair(a: PublicKey, b: PublicKey) -> BridgeResult<(MemoryConnection, MemoryConnection)> {
    let mut binding = [0u8; 32];
    getrandom::fill(&mut binding)
        .map_err(|e| BridgeError::Transport(format!("random source: {e}")))?;
    let (a_tx, b_rx) = mpsc::channel(CAPACITY);
    let (b_tx, a_rx) = mpsc::channel(CAPACITY);
    Ok((
        MemoryConnection {
            peer_key: b,
            binding,
            tx: a_tx,
            rx: a_rx,
        },
        MemoryConnection {
            peer_key: a,
            binding,
            tx: b_tx,
            rx: b_rx,
        },
    ))
}

/// The view a man in the middle creates: `a` talks to the attacker believing
/// it might be `b`, the attacker talks to `b`. Returns `(a's connection,
/// attacker's connection towards a, attacker's connection towards b, b's
/// connection)`. Neither honest side sees the other's key, and the two
/// channels have different bindings - exactly as with a real secure transport.
pub fn intercepted(
    a: PublicKey,
    attacker: PublicKey,
    b: PublicKey,
) -> BridgeResult<(
    MemoryConnection,
    MemoryConnection,
    MemoryConnection,
    MemoryConnection,
)> {
    let (a_side, attacker_to_a) = pair(a, attacker)?;
    let (attacker_to_b, b_side) = pair(attacker, b)?;
    Ok((a_side, attacker_to_a, attacker_to_b, b_side))
}

impl Connection for MemoryConnection {
    fn peer_key(&self) -> PublicKey {
        self.peer_key
    }

    fn channel_binding(&self) -> ChannelBinding {
        self.binding
    }

    fn remote_description(&self) -> String {
        format!("memory:{}", self.peer_key.fingerprint())
    }

    fn split(self: Box<Self>) -> (Box<dyn FrameSink>, Box<dyn FrameSource>) {
        (
            Box::new(MemorySink { tx: Some(self.tx) }),
            Box::new(MemorySource { rx: self.rx }),
        )
    }
}

struct MemorySink {
    tx: Option<mpsc::Sender<Vec<u8>>>,
}

#[async_trait]
impl FrameSink for MemorySink {
    async fn send(&mut self, frame: &[u8]) -> BridgeResult<()> {
        if frame.len() > MAX_FRAME_BYTES {
            return Err(BridgeError::FrameTooLarge {
                size: frame.len(),
                max: MAX_FRAME_BYTES,
            });
        }
        let tx = self.tx.as_ref().ok_or(BridgeError::Closed)?;
        tx.send(frame.to_vec())
            .await
            .map_err(|_| BridgeError::Closed)
    }

    async fn close(&mut self) {
        self.tx = None;
    }
}

struct MemorySource {
    rx: mpsc::Receiver<Vec<u8>>,
}

#[async_trait]
impl FrameSource for MemorySource {
    async fn recv(&mut self) -> BridgeResult<Option<Vec<u8>>> {
        Ok(self.rx.recv().await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(b: u8) -> PublicKey {
        PublicKey([b; 32])
    }

    #[tokio::test]
    async fn frames_flow_both_ways_and_close_ends_the_stream() {
        let (a, b) = pair(key(1), key(2)).unwrap();
        assert_eq!(a.peer_key(), key(2));
        assert_eq!(b.peer_key(), key(1));
        assert_eq!(a.channel_binding(), b.channel_binding());
        let (mut a_tx, mut a_rx) = Box::new(a).split();
        let (mut b_tx, mut b_rx) = Box::new(b).split();
        a_tx.send(b"ping").await.unwrap();
        assert_eq!(b_rx.recv().await.unwrap().unwrap(), b"ping");
        b_tx.send(b"pong").await.unwrap();
        assert_eq!(a_rx.recv().await.unwrap().unwrap(), b"pong");
        a_tx.close().await;
        assert!(b_rx.recv().await.unwrap().is_none());
        assert!(matches!(a_tx.send(b"late").await, Err(BridgeError::Closed)));
    }

    #[tokio::test]
    async fn an_intercepted_path_has_two_different_bindings() {
        let (a, m1, m2, b) = intercepted(key(1), key(9), key(2)).unwrap();
        assert_eq!(a.peer_key(), key(9));
        assert_eq!(b.peer_key(), key(9));
        assert_eq!(a.channel_binding(), m1.channel_binding());
        assert_ne!(a.channel_binding(), b.channel_binding());
        assert_eq!(m2.channel_binding(), b.channel_binding());
    }
}
