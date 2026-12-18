//! `aai-bridge`: the Noise record/frame decoder (`NoiseSource::recv`, through
//! a real loopback TCP listener) and `protocol::Message::decode`.
//!
//! The client side of these tests speaks the wire format directly with
//! `snow`, so it can send what the real sink never would: bad flags, short
//! records, garbage ciphertext, frames over the cap, streams that stop early.

mod common;

use aai_bridge::BridgeError;
use aai_bridge::protocol::{MAX_FRAME_BYTES, Message};
use aai_bridge::transport::noise::{NoiseConfig, NoiseTcpListener, generate_keypair};
use aai_bridge::transport::{Connection, Listener};
use common::*;
use proptest::prelude::*;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Must match `aai-bridge/src/transport/noise.rs` (private constants there).
const PATTERN: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"americanai-bridge/noise-tcp/1";
const TAG_LEN: usize = 16;

/// Small frame cap so oversize frames are cheap to produce.
const MAX_FRAME: usize = 2048;

#[derive(Debug, Clone)]
enum Record {
    /// A properly encrypted record: flag byte + body.
    Sealed { flag: u8, body: Vec<u8> },
    /// A length prefix below the minimum (flag byte + tag).
    Short { len: u16 },
    /// Correct length, random bytes instead of ciphertext.
    Garbage { len: u16 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Outcome {
    Frame(Vec<u8>),
    TooLarge,
    BadFlag,
    TooShort,
    Transport,
    Eof,
}

/// What the decoder must make of `records`, followed by the sender closing.
fn expected(records: &[Record]) -> Outcome {
    if records.is_empty() {
        return Outcome::Eof;
    }
    let mut frame = Vec::new();
    for record in records {
        match record {
            Record::Short { .. } => return Outcome::TooShort,
            Record::Garbage { .. } => return Outcome::Transport,
            Record::Sealed { flag, body } => {
                if frame.len() + body.len() > MAX_FRAME {
                    return Outcome::TooLarge;
                }
                frame.extend_from_slice(body);
                match flag {
                    1 => return Outcome::Frame(frame),
                    0 => {}
                    _ => return Outcome::BadFlag,
                }
            }
        }
    }
    // Ran out of records in the middle of a frame: the read hits EOF.
    Outcome::Transport
}

fn classify(result: Result<Option<Vec<u8>>, BridgeError>) -> Outcome {
    match result {
        Ok(Some(frame)) => Outcome::Frame(frame),
        Ok(None) => Outcome::Eof,
        Err(BridgeError::FrameTooLarge { .. }) => Outcome::TooLarge,
        Err(BridgeError::Protocol(m)) if m.contains("flag") => Outcome::BadFlag,
        Err(BridgeError::Protocol(m)) if m.contains("too short") => Outcome::TooShort,
        Err(BridgeError::Transport(_)) => Outcome::Transport,
        Err(other) => panic!("unexpected error {other:?}"),
    }
}

struct Hub {
    runtime: tokio::runtime::Runtime,
    listener: NoiseTcpListener,
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (private, _) = generate_keypair().unwrap();
        let config = NoiseConfig {
            handshake_timeout: Duration::from_secs(10),
            frame_timeout: Duration::from_secs(10),
            write_timeout: Duration::from_secs(10),
            max_frame_bytes: MAX_FRAME,
            max_pending_handshakes: 64,
        };
        let listener = runtime
            .block_on(NoiseTcpListener::bind("127.0.0.1:0", private, config))
            .unwrap();
        Hub { runtime, listener }
    })
}

async fn write_hs(stream: &mut TcpStream, msg: &[u8]) {
    stream
        .write_all(&u16::try_from(msg.len()).unwrap().to_be_bytes())
        .await
        .unwrap();
    stream.write_all(msg).await.unwrap();
}

async fn read_hs(stream: &mut TcpStream) -> Vec<u8> {
    let mut len = [0u8; 2];
    stream.read_exact(&mut len).await.unwrap();
    let mut msg = vec![0u8; usize::from(u16::from_be_bytes(len))];
    stream.read_exact(&mut msg).await.unwrap();
    msg
}

/// Connect, handshake as initiator, and return the stream with its
/// transport state.
async fn dial(addr: std::net::SocketAddr) -> (TcpStream, snow::StatelessTransportState) {
    let params: snow::params::NoiseParams = PATTERN.parse().unwrap();
    let builder = snow::Builder::new(params.clone());
    let pair = builder.generate_keypair().unwrap();
    let mut hs = snow::Builder::new(params)
        .local_private_key(&pair.private)
        .unwrap()
        .prologue(PROLOGUE)
        .unwrap()
        .build_initiator()
        .unwrap();
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.set_nodelay(true).unwrap();
    let mut buf = [0u8; 1024];
    let mut payload = [0u8; 1024];
    let n = hs.write_message(&[], &mut buf).unwrap();
    write_hs(&mut stream, &buf[..n]).await;
    let msg = read_hs(&mut stream).await;
    hs.read_message(&msg, &mut payload).unwrap();
    let n = hs.write_message(&[], &mut buf).unwrap();
    write_hs(&mut stream, &buf[..n]).await;
    (stream, hs.into_stateless_transport_mode().unwrap())
}

fn wire(state: &snow::StatelessTransportState, records: &[Record], noise: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut nonce = 0u64;
    let mut cipher = vec![0u8; 65_535];
    for record in records {
        match record {
            Record::Sealed { flag, body } => {
                let mut plain = vec![*flag];
                plain.extend_from_slice(body);
                let n = state.write_message(nonce, &plain, &mut cipher).unwrap();
                nonce += 1;
                out.extend_from_slice(&u16::try_from(n).unwrap().to_be_bytes());
                out.extend_from_slice(&cipher[..n]);
            }
            Record::Short { len } => out.extend_from_slice(&len.to_be_bytes()),
            Record::Garbage { len } => {
                out.extend_from_slice(&len.to_be_bytes());
                out.extend((0..usize::from(*len)).map(|i| noise[i % noise.len()]));
            }
        }
    }
    out
}

/// Send `records` cut at `cuts`, close, and return what the hub decoded.
fn run(records: &[Record], cuts: &[usize], noise: &[u8]) -> Outcome {
    let hub = hub();
    hub.runtime.block_on(async {
        let addr = hub.listener.local_addr();
        let accept = async { hub.listener.accept().await.unwrap().unwrap() };
        let ((mut stream, state), connection) = tokio::join!(dial(addr), accept);
        let (_sink, mut source) = connection.split();
        let bytes = wire(&state, records, noise);
        let writer = async move {
            for chunk in split_at_points(&bytes, cuts) {
                // The hub may already have given up on the connection.
                if stream.write_all(&chunk).await.is_err() || stream.flush().await.is_err() {
                    break;
                }
                tokio::task::yield_now().await;
            }
            let _ = stream.shutdown().await;
            stream
        };
        let (result, _stream) = tokio::join!(source.recv(), writer);
        classify(result)
    })
}

fn record() -> impl Strategy<Value = Record> {
    prop_oneof![
        12 => (
            prop_oneof![6 => Just(0u8), 6 => Just(1u8), 1 => any::<u8>()],
            proptest::collection::vec(any::<u8>(), 0..900),
        )
            .prop_map(|(flag, body)| Record::Sealed { flag, body }),
        1 => (0u16..=(TAG_LEN as u16)).prop_map(|len| Record::Short { len }),
        1 => ((TAG_LEN as u16 + 1)..200).prop_map(|len| Record::Garbage { len }),
    ]
}

proptest! {
    #![proptest_config(config_scaled(4))]

    /// The decoder's result matches the specification (frame, too large, bad
    /// flag, too short, failed authentication / EOF) and does not depend on
    /// how the bytes were split on the wire.
    #[test]
    fn frames_decode_the_same_for_any_split(
        records in proptest::collection::vec(record(), 0..6),
        cuts_a in proptest::collection::vec(any::<usize>(), 0..10),
        cuts_b in proptest::collection::vec(any::<usize>(), 0..40),
        noise in proptest::collection::vec(any::<u8>(), 1..64),
    ) {
        let want = expected(&records);
        let a = run(&records, &cuts_a, &noise);
        let b = run(&records, &cuts_b, &noise);
        prop_assert_eq!(&a, &want);
        prop_assert_eq!(&b, &want);
    }
}

proptest! {
    #![proptest_config(config())]

    /// `Message::decode` never panics on arbitrary bytes, and a decoded
    /// message survives a re-encode/decode round trip.
    #[test]
    fn message_decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        if let Ok(message) = Message::decode(&bytes) {
            let again = Message::decode(&message.encode().unwrap()).unwrap();
            prop_assert_eq!(again, message);
        }
    }

    /// JSON-shaped input with every message tag, also never panics.
    #[test]
    fn message_decode_never_panics_on_json(
        tag in proptest::sample::select(vec![
            "hello", "hello_ack", "reject", "goodbye", "halt", "heartbeat", "heartbeat_ack",
            "refused", "reconcile", "reconcile_ack", "lease_offer", "lease_accept",
            "lease_decline", "lease_release", "lease_revoke", "task_event", "task_result",
            "result_ack", "inference_request", "inference_chunk", "inference_end",
            "inference_cancel", "models_advertise", "resource_report", "log_request",
            "log_response", "file_offer", "file_accept", "file_chunk", "file_end", "file_done",
            "nope",
        ]),
        fields in proptest::collection::vec(("[a-z_]{1,12}", prop_oneof![
            Just("null".to_string()),
            any::<i64>().prop_map(|n| n.to_string()),
            any::<f64>().prop_filter("finite", |f| f.is_finite()).prop_map(|f| f.to_string()),
            ".{0,10}".prop_map(|s| serde_json::to_string(&s).unwrap()),
            Just("[]".to_string()),
            Just("{}".to_string()),
            Just("\"00000000-0000-0000-0000-000000000000\"".to_string()),
            Just("\"AAAA\"".to_string()),
        ]), 0..8),
    ) {
        let mut json = format!("{{\"type\":\"{tag}\"");
        for (k, v) in fields {
            json.push_str(&format!(",\"{k}\":{v}"));
        }
        json.push('}');
        let _ = Message::decode(json.as_bytes());
    }

    /// Anything over the frame cap is refused before parsing.
    #[test]
    fn oversize_frames_are_rejected(extra in 1usize..4096, fill in any::<u8>()) {
        let frame = vec![fill; MAX_FRAME_BYTES + extra];
        let refused = matches!(Message::decode(&frame), Err(BridgeError::FrameTooLarge { .. }));
        prop_assert!(refused);
    }
}

/// Deeply nested JSON is refused, not a stack overflow.
#[test]
fn deeply_nested_json_is_refused() {
    for depth in [200usize, 10_000, 200_000] {
        let json = format!(
            "{{\"type\":\"task_result\",\"payload\":{}{}}}",
            "[".repeat(depth),
            "]".repeat(depth)
        );
        if json.len() <= MAX_FRAME_BYTES {
            assert!(Message::decode(json.as_bytes()).is_err(), "depth {depth}");
        }
    }
}
