//! Noise XX over TCP: the real transport.
//!
//! **What is composed here (no home-grown cryptography):** the Noise Protocol
//! Framework as implemented by the `snow` crate, pattern
//! `Noise_XX_25519_ChaChaPoly_BLAKE2s`. XX gives mutual authentication of both
//! static keys and forward secrecy; each device's static key is its pinned
//! identity. This module only adds framing around snow's messages.
//!
//! **Pinning.** The dialling side always knows which key it expects (from the
//! pairing ticket or from its stored hub record) and aborts the handshake
//! *before revealing its own static key* if the responder presents another
//! one. The listening side accepts any key at this layer - it must, or an
//! unpaired device could never pair - and the protocol layer above refuses
//! every key that is neither paired nor presenting a valid pairing proof.
//!
//! **Wire format.** Handshake: three messages, each `u16` big-endian length +
//! bytes (capped at 1 KiB). Afterwards records: `u16` length + ciphertext,
//! where the plaintext is one flag byte (`1` = last record of the frame) plus
//! up to 65 518 bytes; a frame is the concatenation of its records and is
//! capped at [`NoiseConfig::max_frame_bytes`]. Nonces are per-direction
//! counters; TCP keeps records in order and any tampering, replay, reordering
//! or truncation inside a frame fails authentication and ends the connection.
//!
//! **Limits.** Handshakes must finish within `handshake_timeout`; once a
//! frame has started arriving the rest must follow within `frame_timeout`
//! (idle time *between* frames is policed by protocol heartbeats); writes that
//! make no progress for `write_timeout` fail; at most
//! `max_pending_handshakes` unauthenticated connections are in flight, extra
//! ones are dropped.

use super::{ChannelBinding, Connection, Dialer, FrameSink, FrameSource, Listener};
use crate::error::{BridgeError, BridgeResult};
use crate::identity::{KEY_LEN, PrivateKey, PublicKey};
use crate::protocol::MAX_FRAME_BYTES;
use async_trait::async_trait;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Semaphore, mpsc};
use tokio::time::timeout;

pub const NOISE_PATTERN: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
/// Mixed into the handshake hash: a peer speaking a different framing or
/// product fails the handshake instead of being misinterpreted.
const PROLOGUE: &[u8] = b"americanai-bridge/noise-tcp/1";
const MAX_HANDSHAKE_MESSAGE: usize = 1024;
const MAX_RECORD: usize = 65_535;
const TAG_LEN: usize = 16;
/// Payload bytes per record: record limit minus AEAD tag minus the flag byte.
const MAX_RECORD_PAYLOAD: usize = MAX_RECORD - TAG_LEN - 1;
const FLAG_MORE: u8 = 0;
const FLAG_LAST: u8 = 1;

#[derive(Debug, Clone)]
pub struct NoiseConfig {
    pub handshake_timeout: Duration,
    pub frame_timeout: Duration,
    pub write_timeout: Duration,
    pub max_frame_bytes: usize,
    pub max_pending_handshakes: usize,
}

impl Default for NoiseConfig {
    fn default() -> Self {
        Self {
            handshake_timeout: Duration::from_secs(10),
            frame_timeout: Duration::from_secs(30),
            write_timeout: Duration::from_secs(30),
            max_frame_bytes: MAX_FRAME_BYTES,
            max_pending_handshakes: 32,
        }
    }
}

fn params() -> BridgeResult<snow::params::NoiseParams> {
    NOISE_PATTERN
        .parse()
        .map_err(|e| BridgeError::Handshake(format!("noise parameters: {e}")))
}

fn hs_err(e: snow::Error) -> BridgeError {
    BridgeError::Handshake(e.to_string())
}

/// Fresh X25519 static key pair from the operating system's random source.
pub fn generate_keypair() -> BridgeResult<(PrivateKey, PublicKey)> {
    let pair = snow::Builder::new(params()?)
        .generate_keypair()
        .map_err(hs_err)?;
    let public = PublicKey::from_slice(&pair.public)?;
    Ok((PrivateKey::new(pair.private), public))
}

/// The public key belonging to a private key (X25519 base-point multiplication).
pub fn public_key_of(private: &PrivateKey) -> BridgeResult<PublicKey> {
    let bytes = <[u8; KEY_LEN]>::try_from(private.expose())
        .map_err(|_| BridgeError::KeyStore(format!("private key must be {KEY_LEN} bytes")))?;
    Ok(PublicKey(
        curve25519_dalek::montgomery::MontgomeryPoint::mul_base_clamped(bytes).to_bytes(),
    ))
}

async fn write_handshake<S: AsyncWrite + Unpin>(
    stream: &mut S,
    message: &[u8],
) -> BridgeResult<()> {
    let len = u16::try_from(message.len())
        .map_err(|_| BridgeError::Handshake("handshake message too long".into()))?;
    stream.write_all(&len.to_be_bytes()).await?;
    stream.write_all(message).await?;
    stream.flush().await?;
    Ok(())
}

async fn read_handshake<S: AsyncRead + Unpin>(stream: &mut S) -> BridgeResult<Vec<u8>> {
    let mut len = [0u8; 2];
    stream.read_exact(&mut len).await?;
    let len = usize::from(u16::from_be_bytes(len));
    if len > MAX_HANDSHAKE_MESSAGE {
        return Err(BridgeError::Handshake(format!(
            "handshake message of {len} bytes"
        )));
    }
    let mut message = vec![0u8; len];
    stream.read_exact(&mut message).await?;
    Ok(message)
}

struct Established {
    state: snow::StatelessTransportState,
    peer_key: PublicKey,
    binding: ChannelBinding,
}

fn finish(handshake: snow::HandshakeState) -> BridgeResult<Established> {
    let peer_key = PublicKey::from_slice(
        handshake
            .get_remote_static()
            .ok_or_else(|| BridgeError::Handshake("peer sent no static key".into()))?,
    )?;
    let binding = ChannelBinding::try_from(handshake.get_handshake_hash())
        .map_err(|_| BridgeError::Handshake("unexpected handshake hash length".into()))?;
    let state = handshake.into_stateless_transport_mode().map_err(hs_err)?;
    Ok(Established {
        state,
        peer_key,
        binding,
    })
}

/// Initiator side of XX. `expected` is checked as soon as the responder's
/// static key is known, i.e. before message three carries ours.
async fn handshake_initiator<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    private: &PrivateKey,
    expected: Option<PublicKey>,
) -> BridgeResult<Established> {
    let mut hs = snow::Builder::new(params()?)
        .local_private_key(private.expose())
        .map_err(hs_err)?
        .prologue(PROLOGUE)
        .map_err(hs_err)?
        .build_initiator()
        .map_err(hs_err)?;
    let mut buf = [0u8; MAX_HANDSHAKE_MESSAGE];
    let mut payload = [0u8; MAX_HANDSHAKE_MESSAGE];

    let n = hs.write_message(&[], &mut buf).map_err(hs_err)?;
    write_handshake(stream, &buf[..n]).await?;

    let message = read_handshake(stream).await?;
    hs.read_message(&message, &mut payload).map_err(hs_err)?;
    if let Some(expected) = expected {
        let presented = hs
            .get_remote_static()
            .map(PublicKey::from_slice)
            .transpose()?;
        if presented != Some(expected) {
            return Err(BridgeError::PeerKeyMismatch);
        }
    }

    let n = hs.write_message(&[], &mut buf).map_err(hs_err)?;
    write_handshake(stream, &buf[..n]).await?;
    finish(hs)
}

async fn handshake_responder<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    private: &PrivateKey,
) -> BridgeResult<Established> {
    let mut hs = snow::Builder::new(params()?)
        .local_private_key(private.expose())
        .map_err(hs_err)?
        .prologue(PROLOGUE)
        .map_err(hs_err)?
        .build_responder()
        .map_err(hs_err)?;
    let mut buf = [0u8; MAX_HANDSHAKE_MESSAGE];
    let mut payload = [0u8; MAX_HANDSHAKE_MESSAGE];

    let message = read_handshake(stream).await?;
    hs.read_message(&message, &mut payload).map_err(hs_err)?;
    let n = hs.write_message(&[], &mut buf).map_err(hs_err)?;
    write_handshake(stream, &buf[..n]).await?;
    let message = read_handshake(stream).await?;
    hs.read_message(&message, &mut payload).map_err(hs_err)?;
    finish(hs)
}

pub struct NoiseConnection {
    stream: TcpStream,
    established: Established,
    remote: SocketAddr,
    config: NoiseConfig,
}

/// Dial `addr` and authenticate. Pass `expected` whenever the hub's key is
/// known (it always is for pairing by ticket and for reconnects).
pub async fn connect(
    addr: &str,
    private: &PrivateKey,
    expected: Option<PublicKey>,
    config: &NoiseConfig,
) -> BridgeResult<NoiseConnection> {
    let work = async {
        let mut stream = TcpStream::connect(addr)
            .await
            .map_err(|e| BridgeError::Transport(format!("connect {addr}: {e}")))?;
        stream.set_nodelay(true)?;
        let remote = stream.peer_addr()?;
        let established = handshake_initiator(&mut stream, private, expected).await?;
        Ok::<_, BridgeError>(NoiseConnection {
            stream,
            established,
            remote,
            config: config.clone(),
        })
    };
    timeout(config.handshake_timeout, work)
        .await
        .map_err(|_| BridgeError::Timeout("connect and handshake"))?
}

impl Connection for NoiseConnection {
    fn peer_key(&self) -> PublicKey {
        self.established.peer_key
    }

    fn channel_binding(&self) -> ChannelBinding {
        self.established.binding
    }

    fn remote_description(&self) -> String {
        format!("tcp:{}", self.remote)
    }

    fn split(self: Box<Self>) -> (Box<dyn FrameSink>, Box<dyn FrameSource>) {
        let this = *self;
        let (read, write) = this.stream.into_split();
        let state = Arc::new(this.established.state);
        (
            Box::new(NoiseSink {
                write: Some(write),
                state: state.clone(),
                nonce: 0,
                write_timeout: this.config.write_timeout,
                max_frame: this.config.max_frame_bytes,
            }),
            Box::new(NoiseSource {
                read,
                state,
                nonce: 0,
                frame_timeout: this.config.frame_timeout,
                max_frame: this.config.max_frame_bytes,
            }),
        )
    }
}

struct NoiseSink {
    write: Option<OwnedWriteHalf>,
    state: Arc<snow::StatelessTransportState>,
    nonce: u64,
    write_timeout: Duration,
    max_frame: usize,
}

#[async_trait]
impl FrameSink for NoiseSink {
    async fn send(&mut self, frame: &[u8]) -> BridgeResult<()> {
        if frame.len() > self.max_frame {
            return Err(BridgeError::FrameTooLarge {
                size: frame.len(),
                max: self.max_frame,
            });
        }
        // Encrypt the whole frame into one buffer so a frame is one write.
        let records = frame.len().div_ceil(MAX_RECORD_PAYLOAD).max(1);
        let mut wire = Vec::with_capacity(frame.len() + records * (2 + 1 + TAG_LEN));
        let mut plain = Vec::with_capacity(MAX_RECORD_PAYLOAD.min(frame.len()) + 1);
        let mut cipher = vec![0u8; MAX_RECORD];
        let mut chunks = frame.chunks(MAX_RECORD_PAYLOAD).peekable();
        loop {
            let chunk = chunks.next().unwrap_or(&[]);
            let last = chunks.peek().is_none();
            plain.clear();
            plain.push(if last { FLAG_LAST } else { FLAG_MORE });
            plain.extend_from_slice(chunk);
            let n = self
                .state
                .write_message(self.nonce, &plain, &mut cipher)
                .map_err(|e| BridgeError::Transport(format!("encrypt: {e}")))?;
            self.nonce = self
                .nonce
                .checked_add(1)
                .ok_or_else(|| BridgeError::Transport("nonce exhausted".into()))?;
            let len =
                u16::try_from(n).map_err(|_| BridgeError::Transport("record too long".into()))?;
            wire.extend_from_slice(&len.to_be_bytes());
            wire.extend_from_slice(&cipher[..n]);
            if last {
                break;
            }
        }
        let write = self.write.as_mut().ok_or(BridgeError::Closed)?;
        match timeout(self.write_timeout, write.write_all(&wire)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(BridgeError::Transport(format!("write: {e}"))),
            Err(_) => Err(BridgeError::Timeout("write to peer")),
        }
    }

    async fn close(&mut self) {
        if let Some(mut write) = self.write.take() {
            // The peer may already be gone; there is nothing useful to do with that error.
            if let Err(e) = write.shutdown().await {
                tracing::debug!(error = %e, "tcp shutdown");
            }
        }
    }
}

struct NoiseSource {
    read: OwnedReadHalf,
    state: Arc<snow::StatelessTransportState>,
    nonce: u64,
    frame_timeout: Duration,
    max_frame: usize,
}

impl NoiseSource {
    async fn read_record_body(&mut self, len: usize, frame: &mut Vec<u8>) -> BridgeResult<bool> {
        if len < TAG_LEN + 1 {
            return Err(BridgeError::Protocol("record too short".into()));
        }
        let mut cipher = vec![0u8; len];
        self.read
            .read_exact(&mut cipher)
            .await
            .map_err(|e| BridgeError::Transport(format!("read: {e}")))?;
        let mut plain = vec![0u8; len];
        let n = self
            .state
            .read_message(self.nonce, &cipher, &mut plain)
            .map_err(|_| BridgeError::Transport("record failed authentication".into()))?;
        self.nonce = self
            .nonce
            .checked_add(1)
            .ok_or_else(|| BridgeError::Transport("nonce exhausted".into()))?;
        let (flag, body) = plain[..n]
            .split_first()
            .ok_or_else(|| BridgeError::Protocol("empty record".into()))?;
        if frame.len() + body.len() > self.max_frame {
            return Err(BridgeError::FrameTooLarge {
                size: frame.len() + body.len(),
                max: self.max_frame,
            });
        }
        frame.extend_from_slice(body);
        match *flag {
            FLAG_LAST => Ok(true),
            FLAG_MORE => Ok(false),
            other => Err(BridgeError::Protocol(format!(
                "unknown record flag {other}"
            ))),
        }
    }

    /// Everything after the first length prefix, under the frame deadline.
    async fn read_rest(&mut self, first_len: usize) -> BridgeResult<Vec<u8>> {
        let mut frame = Vec::new();
        let mut len = first_len;
        loop {
            if self.read_record_body(len, &mut frame).await? {
                return Ok(frame);
            }
            let mut header = [0u8; 2];
            self.read
                .read_exact(&mut header)
                .await
                .map_err(|e| BridgeError::Transport(format!("read: {e}")))?;
            len = usize::from(u16::from_be_bytes(header));
        }
    }
}

#[async_trait]
impl FrameSource for NoiseSource {
    async fn recv(&mut self) -> BridgeResult<Option<Vec<u8>>> {
        // Waiting for the first byte of a frame may take arbitrarily long
        // (heartbeats police idleness). A clean EOF here is an orderly close.
        let mut header = [0u8; 2];
        match self.read.read(&mut header[..1]).await {
            Ok(0) => return Ok(None),
            Ok(_) => {}
            Err(e) => return Err(BridgeError::Transport(format!("read: {e}"))),
        }
        let frame_timeout = self.frame_timeout;
        let rest = async {
            self.read
                .read_exact(&mut header[1..])
                .await
                .map_err(|e| BridgeError::Transport(format!("read: {e}")))?;
            self.read_rest(usize::from(u16::from_be_bytes(header)))
                .await
        };
        match timeout(frame_timeout, rest).await {
            Ok(frame) => frame.map(Some),
            Err(_) => Err(BridgeError::Timeout("frame from peer")),
        }
    }
}

/// Listening side. Handshakes run concurrently in the background, so a slow or
/// hostile client cannot delay others; only authenticated connections are
/// handed out by [`Listener::accept`].
pub struct NoiseTcpListener {
    local_addr: SocketAddr,
    ready: Mutex<mpsc::Receiver<NoiseConnection>>,
    task: tokio::task::JoinHandle<()>,
}

impl NoiseTcpListener {
    pub async fn bind(addr: &str, private: PrivateKey, config: NoiseConfig) -> BridgeResult<Self> {
        let listener = TcpListener::bind(addr)
            .await
            .map_err(|e| BridgeError::Transport(format!("bind {addr}: {e}")))?;
        let local_addr = listener.local_addr()?;
        let (tx, rx) = mpsc::channel(config.max_pending_handshakes.max(1));
        let permits = Arc::new(Semaphore::new(config.max_pending_handshakes.max(1)));
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, remote) = match listener.accept().await {
                    Ok(pair) => pair,
                    Err(e) => {
                        tracing::warn!(error = %e, "bridge listener accept failed");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                };
                // Shed load instead of queueing unauthenticated sockets.
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    tracing::warn!(%remote, "too many pending handshakes, dropping connection");
                    continue;
                };
                let (tx, private, config) = (tx.clone(), private.clone(), config.clone());
                tokio::spawn(async move {
                    let _permit = permit;
                    if let Err(e) = stream.set_nodelay(true) {
                        tracing::debug!(%remote, error = %e, "set_nodelay");
                    }
                    match timeout(
                        config.handshake_timeout,
                        handshake_responder(&mut stream, &private),
                    )
                    .await
                    {
                        Ok(Ok(established)) => {
                            let connection = NoiseConnection {
                                stream,
                                established,
                                remote,
                                config,
                            };
                            if tx.send(connection).await.is_err() {
                                tracing::debug!(%remote, "listener closed before the connection was accepted");
                            }
                        }
                        Ok(Err(e)) => {
                            tracing::info!(%remote, error = %e, "bridge handshake failed")
                        }
                        Err(_) => tracing::info!(%remote, "bridge handshake timed out"),
                    }
                });
            }
        });
        Ok(Self {
            local_addr,
            ready: Mutex::new(rx),
            task,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Stop accepting. Established sessions are not affected.
    pub fn shutdown(&self) {
        self.task.abort();
    }
}

impl Drop for NoiseTcpListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[async_trait]
impl Listener for NoiseTcpListener {
    async fn accept(&self) -> BridgeResult<Option<Box<dyn Connection>>> {
        Ok(self
            .ready
            .lock()
            .await
            .recv()
            .await
            .map(|c| Box::new(c) as Box<dyn Connection>))
    }
}

/// Dials one hub address, always pinning the hub's key.
pub struct NoiseTcpDialer {
    pub addr: String,
    pub private: PrivateKey,
    pub hub_key: PublicKey,
    pub config: NoiseConfig,
}

#[async_trait]
impl Dialer for NoiseTcpDialer {
    async fn dial(&self) -> BridgeResult<Box<dyn Connection>> {
        Ok(Box::new(
            connect(&self.addr, &self.private, Some(self.hub_key), &self.config).await?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fast() -> NoiseConfig {
        NoiseConfig {
            handshake_timeout: Duration::from_millis(500),
            frame_timeout: Duration::from_millis(200),
            write_timeout: Duration::from_millis(500),
            ..NoiseConfig::default()
        }
    }

    async fn listener(private: &PrivateKey, config: NoiseConfig) -> NoiseTcpListener {
        NoiseTcpListener::bind("127.0.0.1:0", private.clone(), config)
            .await
            .unwrap()
    }

    #[test]
    fn derived_public_key_matches_generated_one() {
        let (private, public) = generate_keypair().unwrap();
        assert_eq!(public_key_of(&private).unwrap(), public);
    }

    #[tokio::test]
    async fn both_sides_authenticate_each_other_and_share_a_binding() {
        let (hub_priv, hub_pub) = generate_keypair().unwrap();
        let (node_priv, node_pub) = generate_keypair().unwrap();
        let l = listener(&hub_priv, fast()).await;
        let addr = l.local_addr().to_string();
        let client = connect(&addr, &node_priv, Some(hub_pub), &fast())
            .await
            .unwrap();
        let server = l.accept().await.unwrap().unwrap();
        assert_eq!(client.peer_key(), hub_pub);
        assert_eq!(server.peer_key(), node_pub);
        assert_eq!(client.channel_binding(), server.channel_binding());

        let (mut c_tx, mut c_rx) = Box::new(client).split();
        let (mut s_tx, mut s_rx) = server.split();
        // Empty, small, and multi-record frames all survive.
        for size in [0usize, 1, 65_518, 65_519, 200_000, MAX_FRAME_BYTES] {
            let frame: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            c_tx.send(&frame).await.unwrap();
            assert_eq!(s_rx.recv().await.unwrap().unwrap(), frame, "size {size}");
        }
        s_tx.send(b"reply").await.unwrap();
        assert_eq!(c_rx.recv().await.unwrap().unwrap(), b"reply");
        assert!(matches!(
            c_tx.send(&vec![0u8; MAX_FRAME_BYTES + 1]).await,
            Err(BridgeError::FrameTooLarge { .. })
        ));
        c_tx.close().await;
        assert!(s_rx.recv().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn dialling_with_the_wrong_pinned_key_fails() {
        let (hub_priv, _) = generate_keypair().unwrap();
        let (_, other_pub) = generate_keypair().unwrap();
        let (node_priv, _) = generate_keypair().unwrap();
        let l = listener(&hub_priv, fast()).await;
        let r = connect(
            &l.local_addr().to_string(),
            &node_priv,
            Some(other_pub),
            &fast(),
        )
        .await;
        assert!(matches!(r, Err(BridgeError::PeerKeyMismatch)));
    }

    #[tokio::test]
    async fn plaintext_on_the_wire_never_contains_the_payload_and_tampering_is_detected() {
        // A relay between node and hub that records everything and flips one
        // bit of the first post-handshake record travelling to the hub.
        let (hub_priv, hub_pub) = generate_keypair().unwrap();
        let (node_priv, _) = generate_keypair().unwrap();
        let l = listener(&hub_priv, fast()).await;
        let hub_addr = l.local_addr();
        let relay = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay_addr = relay.local_addr().unwrap().to_string();
        let seen = Arc::new(parking_lot::Mutex::new(Vec::<u8>::new()));
        let seen_by_relay = seen.clone();
        tokio::spawn(async move {
            let (mut from_node, _) = relay.accept().await.unwrap();
            let mut to_hub = TcpStream::connect(hub_addr).await.unwrap();
            // Handshake: -> e, <- e ee s es, -> s se. Forward faithfully.
            for direction in [true, false, true] {
                let (src, dst) = if direction {
                    (&mut from_node, &mut to_hub)
                } else {
                    (&mut to_hub, &mut from_node)
                };
                let message = read_handshake(src).await.unwrap();
                write_handshake(dst, &message).await.unwrap();
            }
            // First data record: flip a bit.
            let mut record = read_handshake_unbounded(&mut from_node).await;
            seen_by_relay.lock().extend_from_slice(&record);
            record[3] ^= 0x01;
            let len = (record.len() as u16).to_be_bytes();
            to_hub.write_all(&len).await.unwrap();
            to_hub.write_all(&record).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        });

        let client = connect(&relay_addr, &node_priv, Some(hub_pub), &fast())
            .await
            .unwrap();
        let server = l.accept().await.unwrap().unwrap();
        let (mut c_tx, _c_rx) = Box::new(client).split();
        let (_s_tx, mut s_rx) = server.split();
        c_tx.send(b"SECRET-TASK-PAYLOAD-SECRET-TASK-PAYLOAD")
            .await
            .unwrap();
        let got = s_rx.recv().await;
        assert!(
            matches!(got, Err(BridgeError::Transport(ref m)) if m.contains("authentication")),
            "{got:?}"
        );
        let wire = seen.lock().clone();
        assert!(
            !wire.windows(11).any(|w| w == b"SECRET-TASK"),
            "payload must be encrypted on the wire"
        );
    }

    async fn read_handshake_unbounded(stream: &mut TcpStream) -> Vec<u8> {
        let mut len = [0u8; 2];
        stream.read_exact(&mut len).await.unwrap();
        let mut body = vec![0u8; usize::from(u16::from_be_bytes(len))];
        stream.read_exact(&mut body).await.unwrap();
        body
    }

    #[tokio::test]
    async fn a_silent_client_cannot_hold_the_listener_and_a_stalled_frame_times_out() {
        let (hub_priv, hub_pub) = generate_keypair().unwrap();
        let (node_priv, _) = generate_keypair().unwrap();
        let l = listener(&hub_priv, fast()).await;
        let addr = l.local_addr();

        // Never sends a handshake byte; a real client still gets through.
        let _idle = TcpStream::connect(addr).await.unwrap();
        // Sends garbage instead of a handshake.
        let mut garbage = TcpStream::connect(addr).await.unwrap();
        garbage
            .write_all(&[0x00, 0x05, 1, 2, 3, 4, 5])
            .await
            .unwrap();
        let client = connect(&addr.to_string(), &node_priv, Some(hub_pub), &fast())
            .await
            .unwrap();
        let server = l.accept().await.unwrap().unwrap();

        // Announce a record and then stall: the reader gives up after frame_timeout.
        let NoiseConnection { mut stream, .. } = client;
        stream.write_all(&[0x10, 0x00, 0xAA]).await.unwrap();
        let (_tx, mut rx) = server.split();
        assert!(matches!(rx.recv().await, Err(BridgeError::Timeout(_))));
    }
}
