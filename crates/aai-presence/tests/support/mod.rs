//! An in-memory fake Discord: the connector hands the client one end of a
//! duplex stream and the test the other, so the test plays Discord.

#![allow(dead_code)]

use aai_presence::Connector;
use aai_presence::protocol::{self, Opcode};
use serde_json::{Value, json};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::io::DuplexStream;
use tokio::sync::{Mutex, mpsc};

#[derive(Clone)]
pub struct FakeConnector {
    pub running: Arc<AtomicBool>,
    pub attempts: Arc<AtomicUsize>,
    conns: mpsc::UnboundedSender<DuplexStream>,
}

pub struct FakeDiscord {
    pub connector: FakeConnector,
    incoming: Mutex<mpsc::UnboundedReceiver<DuplexStream>>,
}

impl FakeDiscord {
    pub fn new(running: bool) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            connector: FakeConnector {
                running: Arc::new(AtomicBool::new(running)),
                attempts: Arc::new(AtomicUsize::new(0)),
                conns: tx,
            },
            incoming: Mutex::new(rx),
        }
    }

    pub fn set_running(&self, running: bool) {
        self.connector.running.store(running, Ordering::SeqCst);
    }

    pub fn attempts(&self) -> usize {
        self.connector.attempts.load(Ordering::SeqCst)
    }

    /// The next connection the client opens.
    pub async fn accept(&self) -> Peer {
        let stream =
            tokio::time::timeout(Duration::from_secs(600), self.incoming.lock().await.recv())
                .await
                .expect("the client did not connect")
                .expect("connector dropped");
        Peer { stream }
    }

    /// Accept a connection and complete the handshake; returns the peer and
    /// the handshake payload.
    pub async fn accept_ready(&self) -> (Peer, Value) {
        let mut peer = self.accept().await;
        let (op, hello) = peer.read().await;
        assert_eq!(op, Opcode::Handshake as u32);
        peer.write(
            Opcode::Frame,
            json!({"cmd": "DISPATCH", "evt": "READY", "data": {"v": 1, "user": {"username": "owner"}}}),
        )
        .await;
        (peer, hello)
    }
}

impl Connector for FakeConnector {
    type Stream = DuplexStream;

    fn connect(&self) -> impl std::future::Future<Output = io::Result<DuplexStream>> + Send {
        let this = self.clone();
        async move {
            this.attempts.fetch_add(1, Ordering::SeqCst);
            if !this.running.load(Ordering::SeqCst) {
                return Err(io::Error::new(io::ErrorKind::NotFound, "no pipe"));
            }
            let (client, server) = tokio::io::duplex(64 * 1024);
            this.conns
                .send(server)
                .map_err(|_| io::Error::other("fake closed"))?;
            Ok(client)
        }
    }
}

pub struct Peer {
    pub stream: DuplexStream,
}

impl Peer {
    pub async fn read(&mut self) -> (u32, Value) {
        tokio::time::timeout(
            Duration::from_secs(600),
            protocol::read_frame(&mut self.stream),
        )
        .await
        .expect("no frame from the client")
        .expect("bad frame")
    }

    /// Read the next frame if one arrives within `wait`.
    pub async fn try_read(&mut self, wait: Duration) -> Option<(u32, Value)> {
        tokio::time::timeout(wait, protocol::read_frame(&mut self.stream))
            .await
            .ok()
            .map(|r| r.expect("bad frame"))
    }

    pub async fn write(&mut self, op: Opcode, payload: Value) {
        protocol::write_frame(&mut self.stream, op, &payload)
            .await
            .unwrap();
    }

    /// Read a SET_ACTIVITY and answer it; returns its args.
    pub async fn read_set_activity(&mut self) -> Value {
        let (op, frame) = self.read().await;
        assert_eq!(op, Opcode::Frame as u32, "{frame}");
        assert_eq!(frame["cmd"], "SET_ACTIVITY");
        let nonce = frame["nonce"].clone();
        assert!(nonce.as_str().is_some_and(|n| !n.is_empty()));
        self.write(
            Opcode::Frame,
            json!({"cmd": "SET_ACTIVITY", "data": frame["args"]["activity"], "nonce": nonce}),
        )
        .await;
        frame["args"].clone()
    }
}
