# aai-bridge

Cooperation between AmericanAI installations: one **hub** (the installation
that owns the organisation database) and any number of **nodes** (headless
workers, or other full installations).

The Bridge is not a remote shell. A peer can ask only for the fixed set of
operations in `protocol::Message`. Each request is checked against a per-peer
grant table on the receiving side, and the only code that runs on behalf of a
peer is what the embedding application supplies through the `TaskExecutor` and
`InferenceBackend` traits.

## Layers

| Layer | Module | What it does |
|---|---|---|
| Transport | `transport` | Framed, ordered delivery. Proves the peer's static key and yields a channel binding. `transport::noise` is the real one, `transport::memory` is for tests. |
| Wire protocol | `protocol` | JSON messages tagged by `type`, version negotiation, size limits. |
| Identity, pairing | `identity`, `pairing`, `peers` | Device key pair, one-time tickets, the paired-peer table. |
| Authorisation | `grants` | What a paired peer may ask for. |
| Session | `link` (private), `hub`, `node`, `backoff` | Hello, heartbeats, reconnection, reconciliation. |
| Work | `lease`, `held`, `app`, `files`, `resources` | Fenced task leases, inference streams, resource reports, file transfer. |
| Audit | `audit` | `bridge_audit` rows for every security-relevant decision. |

Nothing above the transport knows about TCP or Noise. A second transport
implements `Connection`, `FrameSink`, `FrameSource`, `Dialer` and `Listener`.

## Design decisions

### Transport: Noise XX over TCP

`Noise_XX_25519_ChaChaPoly_BLAKE2s` via the `snow` crate, over a tokio
`TcpStream`. Both sides send their static X25519 key inside the handshake; the
dialer pins the hub's key (from the ticket, later from the peer table) and the
hub looks the node's key up in its peer table. The handshake hash is the
channel binding used by pairing.

Why this and not TLS: with pinned raw keys there is no certificate machinery
to configure or get wrong, the dependency is small and pure Rust, and it
builds quickly on Windows.

Records are a 2-byte length plus ciphertext. A frame larger than one Noise
record is split; the first plaintext byte of each record says whether it is
the last. Cipher state is `snow`'s stateless transport state with one nonce
counter per direction, so reading and writing never share a lock.

**iroh was evaluated and not implemented.** A scratch crate depending on
`iroh = "1.7"` compiled on this Windows machine in 2 min 10 s cold: 368 crates
in the lockfile, about 1.3 GB of debug artifacts. Only the build was verified;
no connection was made with it. It was left out because the build cost lands
on every developer and CI run, and because iroh identities are Ed25519 while
this crate's identity is X25519, so it needs a second device key or a key
type change. It fits behind the transport traits as an optional feature; NAT
traversal is what it would add. Until then a node must be able to open a TCP
connection to the hub (LAN, VPN, or a forwarded port).

### Identity

One X25519 key pair per installation. The public key and device id are in
`bridge_local_device`. The private key goes through the `KeyStore` trait and
is never written to the database: `MemoryKeyStore` for tests, `OsKeyStore`
(feature `os-keystore`, Windows Credential Manager through `keyring`) for
real use. On load the public key is re-derived from the stored private key and
compared, so a swapped key store entry is detected.

### Pairing

The hub operator creates a ticket and passes it to the node operator out of
band. Its text form is `AAIB1-...`: base32 of the hub key, a code id, a
16-byte secret and a 2-byte checksum that catches typing errors.

1. The node dials the hub, pinning the hub key from the ticket.
2. The node sends `HMAC-SHA-256(secret, context, channel binding, node key,
   hub key, node device id)`.
3. The hub verifies it, stores the node as a peer with the grants chosen when
   the ticket was created, and answers with its own HMAC under a different
   context string.
4. The node verifies that and stores the hub as a peer.

Because the proof covers the channel binding, a man in the middle relaying it
onto his own channel gets a proof that does not verify. Codes are single use,
live 10 minutes, are burned after 3 bad proofs, and exist only in memory, so a
hub restart cancels pending tickets. At most 16 are pending; 10 failures in
60 seconds lock pairing for everyone until the window passes. The peer is
told only that pairing failed; the audit log has the exact reason.

### Grants

`GrantSet` per peer: `run_tasks`, `serve_inference`, `request_inference`,
`report_resources`, `view_logs`, `file_transfer` (a root directory, a size
cap, an overwrite flag). The default allows resource reports and nothing
else. Each installation stores what it allows *the peer* to ask of it and
checks that itself; nothing a peer says about its own rights is believed. A
refused request produces a `Refused` message and an audit row. Grant changes
and revocation apply to the live session immediately; revocation closes it
and drops the device's leases.

### Sessions

`Hello` carries the supported protocol range and both sides settle on the
highest common version. Version 2 adds `Halt`; everything else is as in
version 1, and a version-1 peer is still accepted. The node heartbeats; the hub
closes a session that has been silent for longer than the heartbeat timeout,
and the node does the same for a silent hub. `BridgeNode::run` reconnects with
exponential backoff and jitter, and stops only for errors a retry cannot fix
(revoked, unpaired, key mismatch, no common version).

After every reconnect the node sends `Reconcile` with the leases it holds. The
hub confirms the ones that are still current (and renews them) and names the
rest, which the node drops along with any result it had ready.

Limits: frames 1 MiB, file chunks 48 KiB, outbound queue 256 messages per
session, every transport read and write under a timeout, 32 concurrent
unauthenticated handshakes.

### Leased tasks

This is the part that has to be right: a task must never be completed twice
and a node that lost its lease must not be able to write a result.

- `bridge_tasks.fencing_token` only grows. Every grant increments it and
  stamps the new lease with it.
- A partial unique index allows one live (`offered` or `active`) lease per
  task. A second grant fails in the database, not in application code.
- Accepting a result is one conditional `UPDATE` that matches lease id,
  device, fencing token and live state. A late, replayed or forged result
  matches no row, is audited as `lease_rejected`, and the sender is told to
  stop.
- The hub's deadline is `last renewal + ttl + grace`. The node is told only
  `ttl` and stops working at `last heartbeat sent + ttl` by its own clock. The
  node therefore gives up before the hub reassigns, as long as its clock does
  not run slow by more than the grace period. If it does, the fencing token
  still rejects its result.
- `DisconnectPolicy::Reassign { grace }` moves the task to another node after
  expiry. `DisconnectPolicy::Wait` leaves it with its node until an operator
  calls `reassign_task`.
- Dispatch picks the least-loaded eligible online node, skips nodes that
  declined the task, and puts nodes that already lost a lease for it last.
- A node persists held leases (`bridge_held_leases`) and, on restart, resumes
  those that are still valid locally; the executor sees `resumed = true`.

The hub writes the database first and sends the message second. A crash
between the two leaves a lease that expires normally.

### Emergency stop

`BridgeHub::halt` is the owner's emergency stop for the Bridge. It revokes
every live lease (the node is told `LeaseRevoke { reason: cancelled }`, a
late result is rejected by the fencing token, the task is pending again),
cancels every inference request in flight on every session in both
directions, and sends `Halt` to each connected node on version 2. A node
receiving `Halt` stops every executor it runs for that hub, gives the leases
back with any undelivered result, stops inference on the session and emits
`NodeEvent::Halted`. Only a hub sends `Halt`; from a node it is a protocol
violation. A version-1 node is stopped by the revocations and cancellations
alone (`HaltReport::devices_without_halt` counts them).

Until `BridgeHub::resume`: nothing is dispatched or offered
(`assign_task` and `infer` fail with `BridgeError::Halted`), inference
requests from nodes are refused, and a node that connects is sent `Halt`
right after its `HelloAck`. The flag is in memory; the application re-applies
its persisted stop at startup. Both transitions are audited
(`emergency_stop`, `emergency_stop_released`, `halt_received` on the node).

### Inference

The payload is opaque JSON, so the Bridge is independent of any model API.
Chunks stream back with backpressure; dropping the `InferenceStream` or
calling `cancel` sends `InferenceCancel`; the final message carries usage.
Either side can serve or request, each direction under its own grant.

### Resources

`SysinfoProbe` reports CPU, memory and disks through `sysinfo`. GPUs are
`None` unless `sysinfo` returns them; unknown VRAM never satisfies a VRAM
requirement. Toolchains, running models and running agents come from the
application through `NodeInventory`. `BridgeHub::eligible_nodes` filters by a
`Requirements` value and `node_eligibility` gives the reason for each node.

### File transfer

Push only, sender to receiver, into the root named by the receiver's grant.
The path must be relative, with no `..`, drive, root, reserved Windows device
name or alternate data stream, and the resolved parent is checked against the
canonical root so a link inside the root cannot lead out. Data goes to
`.aai-partial/` under the root and is renamed into place only after the size
and SHA-256 match. The partial file is named after the content hash and size, so
offering the same content again resumes an interrupted transfer. Size is capped by the grant.

### Audit and events

`bridge_audit` records pairing attempts, grant changes, revocations, refused
requests, lease decisions, session timeouts and file transfers. The hub also
writes existing core events (`AgentStatusChanged`, `TaskAssigned`,
`TaskStatusChanged`, `ModelsDiscovered`, `ModelRequestCompleted`) to the event
log and then the bus. Bridge-specific event kinds do not exist in `aai-core`
yet.

## Headless node

```text
aai-bridge-node --config node.json --data-dir <dir> [--pair <ticket>]
```

```json
{
  "hub_addr": "192.168.1.10:7411",
  "device_name": "build-box",
  "toolchains": ["rust"],
  "file_root": "D:/bridge-inbox",
  "max_file_bytes": 67108864,
  "allow_overwrite": false
}
```

Only `hub_addr` and `device_name` are required. The binary reports resources
and accepts files if `file_root` is set. It links no executor and no inference
backend, so it declines task offers. Ctrl+C disconnects cleanly. Installing it
as a Windows service is not done here.

## Not included

- An iroh (or any NAT-traversing) transport, and LAN discovery.
- More than one hub session per node at a time.
- Persisting task progress and log lines on the hub; they are delivered as
  `HubEvent`s only.
- Forcibly stopping an executor that ignores its cancel signal. Its result is
  discarded, but it keeps using the machine until it returns.
- Pull-style file transfer (asking a peer to send a file).

## Tests

```text
cargo test -p aai-bridge --target-dir target/agent-bridge
```

Protocol and lease tests run over the in-memory transport with a `ManualClock`
and separate temp-file databases per installation. `tests/bridge/e2e.rs` runs
two installations over the Noise TCP transport on loopback.
