//! Explicit, two-sided pairing by one-time code.
//!
//! 1. The hub operator asks the hub for a [`PairingTicket`]. It contains the
//!    hub's public key, a public code id and a 128-bit random secret, and is
//!    shown as text (or a QR code) for a short time.
//! 2. The node operator enters the ticket on the node. The node dials the hub,
//!    and the transport refuses to continue unless the hub proves possession of
//!    exactly the key in the ticket.
//! 3. Inside the secure channel the node sends `HMAC-SHA-256(secret, "node" ||
//!    channel binding || node key || hub key || node device id)`. The hub
//!    verifies it and answers with the mirror-image proof, which the node
//!    verifies. Only then do both sides persist each other's key.
//!
//! The secret itself never crosses the wire, the proofs are bound to the one
//! secure channel they were computed for (a relayed proof is void), and each
//! side authenticates the other's static key. Codes are single use, expire,
//! are burned after a few wrong proofs, and all failures feed a global rate
//! limit. Pending codes live in memory only: restarting the hub invalidates
//! them, and no secret is written to the database.

use crate::clock::Clock;
use crate::error::{BridgeError, BridgeResult, PairingFailure};
use crate::grants::GrantSet;
use crate::identity::{KEY_LEN, PublicKey};
use crate::transport::ChannelBinding;
use aai_core::id::DeviceId;
use chrono::{DateTime, Utc};
use data_encoding::{BASE32_NOPAD, HEXLOWER};
use hmac::{Hmac, KeyInit, Mac};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

const TICKET_PREFIX: &str = "AAIB1";
const CODE_ID_LEN: usize = 4;
const SECRET_LEN: usize = 16;
const CHECK_LEN: usize = 2;
const NODE_CONTEXT: &[u8] = b"americanai-bridge/pair/v1/node";
const HUB_CONTEXT: &[u8] = b"americanai-bridge/pair/v1/hub";

/// What the hub operator hands to the node operator. Treat like a password
/// until it is used or expires.
#[derive(Clone)]
pub struct PairingTicket {
    pub hub_key: PublicKey,
    pub code_id: String,
    secret: Zeroizing<[u8; SECRET_LEN]>,
}

impl PairingTicket {
    /// Text form: `AAIB1-XXXXX-XXXXX-...` (base32, with a checksum that
    /// catches typing errors before any network traffic happens).
    pub fn encode(&self) -> String {
        let mut raw = Zeroizing::new(Vec::with_capacity(
            KEY_LEN + CODE_ID_LEN + SECRET_LEN + CHECK_LEN,
        ));
        raw.extend_from_slice(self.hub_key.as_bytes());
        // code_id is always produced by `HEXLOWER.encode` of CODE_ID_LEN bytes.
        raw.extend_from_slice(
            &HEXLOWER
                .decode(self.code_id.as_bytes())
                .unwrap_or_else(|_| vec![0; CODE_ID_LEN]),
        );
        raw.extend_from_slice(self.secret.as_slice());
        let check = Sha256::digest(raw.as_slice());
        raw.extend_from_slice(&check[..CHECK_LEN]);
        let text = Zeroizing::new(BASE32_NOPAD.encode(&raw));
        let mut out = String::from(TICKET_PREFIX);
        for group in text.as_bytes().chunks(5) {
            out.push('-');
            out.extend(group.iter().map(|b| char::from(*b)));
        }
        out
    }

    pub fn parse(text: &str) -> BridgeResult<Self> {
        let malformed = || BridgeError::Pairing(PairingFailure::MalformedTicket);
        let compact: String = text
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_uppercase();
        let body = compact.strip_prefix(TICKET_PREFIX).ok_or_else(malformed)?;
        let raw = Zeroizing::new(
            BASE32_NOPAD
                .decode(body.as_bytes())
                .map_err(|_| malformed())?,
        );
        if raw.len() != KEY_LEN + CODE_ID_LEN + SECRET_LEN + CHECK_LEN {
            return Err(malformed());
        }
        let (data, check) = raw.split_at(raw.len() - CHECK_LEN);
        if Sha256::digest(data)[..CHECK_LEN] != *check {
            return Err(malformed());
        }
        let mut secret = Zeroizing::new([0u8; SECRET_LEN]);
        secret.copy_from_slice(&data[KEY_LEN + CODE_ID_LEN..]);
        Ok(Self {
            hub_key: PublicKey::from_slice(&data[..KEY_LEN])?,
            code_id: HEXLOWER.encode(&data[KEY_LEN..KEY_LEN + CODE_ID_LEN]),
            secret,
        })
    }

    /// The proof the node sends in its `Hello`.
    pub fn node_proof(
        &self,
        binding: &ChannelBinding,
        node_key: &PublicKey,
        node_device: DeviceId,
    ) -> BridgeResult<String> {
        proof(
            self.secret.as_slice(),
            NODE_CONTEXT,
            binding,
            node_key,
            &self.hub_key,
            node_device,
        )
        .map(|p| HEXLOWER.encode(&p))
    }

    /// Check the hub's answer. Fails unless the hub knows the secret and is on
    /// the same secure channel as the node.
    pub fn verify_hub_confirm(
        &self,
        confirm_hex: &str,
        binding: &ChannelBinding,
        node_key: &PublicKey,
        hub_device: DeviceId,
    ) -> BridgeResult<()> {
        verify(
            self.secret.as_slice(),
            HUB_CONTEXT,
            binding,
            node_key,
            &self.hub_key,
            hub_device,
            confirm_hex,
        )
        .map_err(BridgeError::Pairing)
    }
}

impl fmt::Debug for PairingTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "PairingTicket(code {}, hub {}, secret <redacted>)",
            self.code_id,
            self.hub_key.fingerprint()
        )
    }
}

/// Digits of the check number both screens show, in groups of three.
const CHECK_NUMBER_DIGITS: u64 = 1_000_000_000;
/// Work per try for someone looking for a key that gives a chosen number.
const CHECK_NUMBER_ROUNDS: u32 = 100_000;

/// The number both owners' screens show after pairing, e.g. `482 190 339`.
/// It depends on the two public keys only. When it is the same on both
/// screens, each side holds the other's real key and nobody sits in between,
/// even if the code itself was seen or changed on its way.
///
/// PBKDF2-HMAC-SHA-256 (one block) makes each guess costly, so a third party
/// cannot search for a key pair that shows the same number while the pairing
/// is waiting. This takes a fraction of a second: call it off the async threads.
pub fn check_number(hub: &PublicKey, node: &PublicKey) -> String {
    let mut keyed = <Hmac<Sha256> as KeyInit>::new(&Default::default());
    keyed.update(b"americanai-bridge/check-number/v1");
    keyed.update(hub.as_bytes());
    keyed.update(node.as_bytes());
    let password = keyed.finalize().into_bytes();
    let mut keyed_block = hmac::digest::Key::<Hmac<Sha256>>::default();
    keyed_block[..password.len()].copy_from_slice(&password);
    let prf = <Hmac<Sha256> as KeyInit>::new(&keyed_block);
    let mut round = {
        let mut m = prf.clone();
        m.update(b"americanai-bridge");
        m.update(&1u32.to_be_bytes());
        m.finalize().into_bytes()
    };
    let mut out = round;
    for _ in 1..CHECK_NUMBER_ROUNDS {
        let mut m = prf.clone();
        m.update(&round);
        round = m.finalize().into_bytes();
        for (o, r) in out.iter_mut().zip(round.iter()) {
            *o ^= r;
        }
    }
    let mut first = [0u8; 8];
    first.copy_from_slice(&out[..8]);
    let n = u64::from_be_bytes(first) % CHECK_NUMBER_DIGITS;
    format!(
        "{:03} {:03} {:03}",
        n / 1_000_000,
        n / 1000 % 1000,
        n % 1000
    )
}

fn mac(
    secret: &[u8],
    context: &[u8],
    binding: &ChannelBinding,
    node: &PublicKey,
    hub: &PublicKey,
    device: DeviceId,
) -> Result<Hmac<Sha256>, PairingFailure> {
    // Every field has a fixed length, so plain concatenation is unambiguous.
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(secret).map_err(|_| PairingFailure::BadProof)?;
    mac.update(context);
    mac.update(binding);
    mac.update(node.as_bytes());
    mac.update(hub.as_bytes());
    mac.update(device.as_uuid().as_bytes());
    Ok(mac)
}

fn proof(
    secret: &[u8],
    context: &[u8],
    binding: &ChannelBinding,
    node: &PublicKey,
    hub: &PublicKey,
    device: DeviceId,
) -> BridgeResult<Vec<u8>> {
    Ok(mac(secret, context, binding, node, hub, device)
        .map_err(BridgeError::Pairing)?
        .finalize()
        .into_bytes()
        .to_vec())
}

/// Constant-time verification of a hex proof.
fn verify(
    secret: &[u8],
    context: &[u8],
    binding: &ChannelBinding,
    node: &PublicKey,
    hub: &PublicKey,
    device: DeviceId,
    proof_hex: &str,
) -> Result<(), PairingFailure> {
    let presented = HEXLOWER
        .decode(proof_hex.as_bytes())
        .map_err(|_| PairingFailure::BadProof)?;
    mac(secret, context, binding, node, hub, device)?
        .verify_slice(&presented)
        .map_err(|_| PairingFailure::BadProof)
}

#[derive(Debug, Clone)]
pub struct PairingConfig {
    /// How long a code is valid.
    pub code_ttl: Duration,
    /// Wrong proofs after which a code is destroyed.
    pub max_attempts_per_code: u32,
    /// Failed attempts (any code, any peer) tolerated per `failure_window`.
    pub max_failures_per_window: usize,
    pub failure_window: Duration,
    /// Codes that may be outstanding at once.
    pub max_pending_codes: usize,
}

impl Default for PairingConfig {
    fn default() -> Self {
        Self {
            code_ttl: Duration::from_secs(600),
            max_attempts_per_code: 3,
            max_failures_per_window: 10,
            failure_window: Duration::from_secs(60),
            max_pending_codes: 16,
        }
    }
}

struct PendingCode {
    secret: Zeroizing<[u8; SECRET_LEN]>,
    expires_at: DateTime<Utc>,
    grants: GrantSet,
    failed_attempts: u32,
}

#[derive(Default)]
struct State {
    pending: HashMap<String, PendingCode>,
    /// Ids of consumed codes, kept until they would have expired anyway, so a
    /// replay is reported as "already used" rather than "unknown".
    used: HashMap<String, DateTime<Utc>>,
    failures: VecDeque<DateTime<Utc>>,
}

/// Result of a successful verification on the hub.
#[derive(Debug)]
pub struct PairingApproval {
    /// What the hub will allow the new node, as chosen when the code was made.
    pub grants: GrantSet,
    /// The hub's proof for the node.
    pub confirm: String,
}

/// Hub-side registry of outstanding pairing codes.
pub struct PairingManager {
    clock: Arc<dyn Clock>,
    config: PairingConfig,
    state: Mutex<State>,
}

impl PairingManager {
    pub fn new(clock: Arc<dyn Clock>, config: PairingConfig) -> Self {
        Self {
            clock,
            config,
            state: Mutex::new(State::default()),
        }
    }

    /// Mint a one-time code. `grants` is what the hub will allow whichever
    /// device pairs with it.
    pub fn create(&self, hub_key: PublicKey, grants: GrantSet) -> BridgeResult<PairingTicket> {
        let now = self.clock.now();
        let mut state = self.state.lock();
        state.pending.retain(|_, c| c.expires_at > now);
        state.used.retain(|_, until| *until > now);
        if state.pending.len() >= self.config.max_pending_codes {
            return Err(BridgeError::Conflict(
                "too many outstanding pairing codes".into(),
            ));
        }
        let mut secret = Zeroizing::new([0u8; SECRET_LEN]);
        let mut id = [0u8; CODE_ID_LEN];
        let rng = |e: getrandom::Error| BridgeError::Internal(format!("random source: {e}"));
        getrandom::fill(secret.as_mut_slice()).map_err(rng)?;
        let code_id = loop {
            getrandom::fill(&mut id).map_err(rng)?;
            let candidate = HEXLOWER.encode(&id);
            if !state.pending.contains_key(&candidate) && !state.used.contains_key(&candidate) {
                break candidate;
            }
        };
        let expires_at = crate::clock::add_ms(
            now,
            u64::try_from(self.config.code_ttl.as_millis()).unwrap_or(u64::MAX),
        );
        state.pending.insert(
            code_id.clone(),
            PendingCode {
                secret: secret.clone(),
                expires_at,
                grants,
                failed_attempts: 0,
            },
        );
        Ok(PairingTicket {
            hub_key,
            code_id,
            secret,
        })
    }

    /// Verify a node's proof and consume the code. Any failure counts against
    /// the rate limit; the caller audits the precise reason and tells the peer
    /// only that pairing failed.
    // Every argument is a distinct input of the proof transcript; bundling
    // them would only move the list to the call site.
    #[allow(clippy::too_many_arguments)]
    pub fn verify(
        &self,
        code_id: &str,
        proof_hex: &str,
        binding: &ChannelBinding,
        node_key: &PublicKey,
        hub_key: &PublicKey,
        node_device: DeviceId,
        hub_device: DeviceId,
    ) -> Result<PairingApproval, PairingFailure> {
        let now = self.clock.now();
        let mut state = self.state.lock();
        let window =
            chrono::Duration::from_std(self.config.failure_window).unwrap_or(chrono::Duration::MAX);
        while state
            .failures
            .front()
            .is_some_and(|t| now.signed_duration_since(*t) >= window)
        {
            state.failures.pop_front();
        }
        if state.failures.len() >= self.config.max_failures_per_window {
            return Err(PairingFailure::RateLimited);
        }
        let outcome = Self::check(
            &mut state,
            &self.config,
            now,
            code_id,
            proof_hex,
            binding,
            node_key,
            hub_key,
            node_device,
        );
        match outcome {
            Ok(code) => {
                state.used.insert(code_id.to_string(), code.expires_at);
                let confirm = mac(
                    code.secret.as_slice(),
                    HUB_CONTEXT,
                    binding,
                    node_key,
                    hub_key,
                    hub_device,
                )?;
                Ok(PairingApproval {
                    grants: code.grants,
                    confirm: HEXLOWER.encode(&confirm.finalize().into_bytes()),
                })
            }
            Err(failure) => {
                state.failures.push_back(now);
                Err(failure)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn check(
        state: &mut State,
        config: &PairingConfig,
        now: DateTime<Utc>,
        code_id: &str,
        proof_hex: &str,
        binding: &ChannelBinding,
        node_key: &PublicKey,
        hub_key: &PublicKey,
        node_device: DeviceId,
    ) -> Result<PendingCode, PairingFailure> {
        let Some(code) = state.pending.get_mut(code_id) else {
            return Err(if state.used.contains_key(code_id) {
                PairingFailure::AlreadyUsed
            } else {
                PairingFailure::UnknownCode
            });
        };
        if code.expires_at <= now {
            state.pending.remove(code_id);
            return Err(PairingFailure::Expired);
        }
        if let Err(failure) = verify(
            code.secret.as_slice(),
            NODE_CONTEXT,
            binding,
            node_key,
            hub_key,
            node_device,
            proof_hex,
        ) {
            code.failed_attempts += 1;
            if code.failed_attempts >= config.max_attempts_per_code {
                state.pending.remove(code_id);
            }
            return Err(failure);
        }
        state
            .pending
            .remove(code_id)
            .ok_or(PairingFailure::UnknownCode)
    }

    /// Withdraw an unused code.
    pub fn cancel(&self, code_id: &str) -> bool {
        self.state.lock().pending.remove(code_id).is_some()
    }

    pub fn pending_count(&self) -> usize {
        let now = self.clock.now();
        self.state
            .lock()
            .pending
            .values()
            .filter(|c| c.expires_at > now)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check_number_depends_on_both_keys_and_who_is_the_hub() {
        let key = |n: u8| PublicKey::from_hex(&HEXLOWER.encode(&[n; 32])).unwrap();
        let shown = check_number(&key(1), &key(2));
        assert_eq!(shown, check_number(&key(1), &key(2)));
        assert_ne!(shown, check_number(&key(2), &key(1)));
        assert_ne!(shown, check_number(&key(1), &key(3)));
        assert_eq!(shown.len(), 11, "{shown}");
        assert!(
            shown
                .split(' ')
                .all(|g| g.len() == 3 && g.parse::<u16>().is_ok())
        );
    }
    use crate::clock::ManualClock;

    struct Fixture {
        clock: ManualClock,
        manager: PairingManager,
        hub_key: PublicKey,
        node_key: PublicKey,
        hub_device: DeviceId,
        node_device: DeviceId,
        binding: ChannelBinding,
    }

    fn fixture() -> Fixture {
        let clock = ManualClock::default();
        Fixture {
            manager: PairingManager::new(Arc::new(clock.clone()), PairingConfig::default()),
            clock,
            hub_key: PublicKey([1; 32]),
            node_key: PublicKey([2; 32]),
            hub_device: DeviceId::new(),
            node_device: DeviceId::new(),
            binding: [7; 32],
        }
    }

    impl Fixture {
        fn ticket(&self) -> PairingTicket {
            self.manager
                .create(self.hub_key, GrantSet::default().with_run_tasks())
                .unwrap()
        }
        fn try_pair(
            &self,
            t: &PairingTicket,
            proof: &str,
        ) -> Result<PairingApproval, PairingFailure> {
            self.manager.verify(
                &t.code_id,
                proof,
                &self.binding,
                &self.node_key,
                &self.hub_key,
                self.node_device,
                self.hub_device,
            )
        }
        fn good_proof(&self, t: &PairingTicket) -> String {
            t.node_proof(&self.binding, &self.node_key, self.node_device)
                .unwrap()
        }
    }

    #[test]
    fn ticket_text_roundtrips_tolerates_formatting_and_detects_typos() {
        let f = fixture();
        let t = f.ticket();
        let text = t.encode();
        assert!(text.starts_with("AAIB1-"));
        let parsed =
            PairingTicket::parse(&format!("  {}\n", text.to_lowercase().replace('-', " ")))
                .unwrap();
        assert_eq!(parsed.hub_key, t.hub_key);
        assert_eq!(parsed.code_id, t.code_id);
        assert_eq!(f.good_proof(&parsed), f.good_proof(&t));

        let mut typo: Vec<char> = text.chars().collect();
        let i = typo.len() - 3;
        typo[i] = if typo[i] == 'A' { 'B' } else { 'A' };
        assert!(PairingTicket::parse(&typo.into_iter().collect::<String>()).is_err());
        assert!(PairingTicket::parse("AAIB1-ABCDE").is_err());
        assert!(PairingTicket::parse("").is_err());
        assert!(!format!("{t:?}").contains(&HEXLOWER.encode(t.secret.as_slice())));
    }

    #[test]
    fn a_correct_proof_pairs_once_and_both_proofs_verify() {
        let f = fixture();
        let t = f.ticket();
        let approval = f.try_pair(&t, &f.good_proof(&t)).unwrap();
        assert!(approval.grants.run_tasks);
        t.verify_hub_confirm(&approval.confirm, &f.binding, &f.node_key, f.hub_device)
            .unwrap();
        // The hub's confirmation cannot be replayed as a node proof, nor verified on another channel.
        assert!(
            t.verify_hub_confirm(&approval.confirm, &[8; 32], &f.node_key, f.hub_device)
                .is_err()
        );
        assert!(
            t.verify_hub_confirm(&f.good_proof(&t), &f.binding, &f.node_key, f.hub_device)
                .is_err()
        );
        // Single use.
        assert_eq!(
            f.try_pair(&t, &f.good_proof(&t)).unwrap_err(),
            PairingFailure::AlreadyUsed
        );
    }

    #[test]
    fn proofs_are_bound_to_channel_keys_and_device() {
        let f = fixture();
        let t = f.ticket();
        let other_channel = t.node_proof(&[9; 32], &f.node_key, f.node_device).unwrap();
        assert_eq!(
            f.try_pair(&t, &other_channel).unwrap_err(),
            PairingFailure::BadProof
        );
        let other_key = t
            .node_proof(&f.binding, &PublicKey([3; 32]), f.node_device)
            .unwrap();
        assert_eq!(
            f.try_pair(&t, &other_key).unwrap_err(),
            PairingFailure::BadProof
        );
        let other_device = t
            .node_proof(&f.binding, &f.node_key, DeviceId::new())
            .unwrap();
        // Third wrong proof burns the code: even the right proof no longer works.
        assert_eq!(
            f.try_pair(&t, &other_device).unwrap_err(),
            PairingFailure::BadProof
        );
        assert_eq!(
            f.try_pair(&t, &f.good_proof(&t)).unwrap_err(),
            PairingFailure::UnknownCode
        );
    }

    #[test]
    fn codes_expire() {
        let f = fixture();
        let t = f.ticket();
        f.clock.advance(Duration::from_secs(601));
        assert_eq!(
            f.try_pair(&t, &f.good_proof(&t)).unwrap_err(),
            PairingFailure::Expired
        );
        assert_eq!(f.manager.pending_count(), 0);
    }

    #[test]
    fn failures_are_rate_limited_globally_and_the_limit_recovers() {
        let f = fixture();
        for _ in 0..10 {
            let r = f.manager.verify(
                "deadbeef",
                "00",
                &f.binding,
                &f.node_key,
                &f.hub_key,
                f.node_device,
                f.hub_device,
            );
            assert_eq!(r.unwrap_err(), PairingFailure::UnknownCode);
        }
        // Even a valid code is refused while the limit is hit - and is not consumed.
        let t = f.ticket();
        assert_eq!(
            f.try_pair(&t, &f.good_proof(&t)).unwrap_err(),
            PairingFailure::RateLimited
        );
        f.clock.advance(Duration::from_secs(61));
        assert!(f.try_pair(&t, &f.good_proof(&t)).is_ok());
    }

    #[test]
    fn outstanding_codes_are_capped_and_can_be_cancelled() {
        let f = fixture();
        let tickets: Vec<_> = (0..16).map(|_| f.ticket()).collect();
        assert!(f.manager.create(f.hub_key, GrantSet::default()).is_err());
        assert!(f.manager.cancel(&tickets[0].code_id));
        assert_eq!(
            f.try_pair(&tickets[0], &f.good_proof(&tickets[0]))
                .unwrap_err(),
            PairingFailure::UnknownCode
        );
        assert!(f.manager.create(f.hub_key, GrantSet::default()).is_ok());
    }
}
