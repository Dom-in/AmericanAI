# Bridge

The Bridge is meant to let one AmericanAI installation (the hub, which owns
the organisation database) use the hardware of other machines the owner
controls (nodes): run leased tasks there, use their local models, read their
resource reports. Nodes dial out to the hub; the hub never dials a node.

**Status: In progress.** `aai-bridge` is uncommitted and was changing while
this document was written (modules `hub`, `node` and `link` appeared during
the day, 2026-12-17). It has unit tests inside the source files (about 36
when counted) and an empty `tests/` directory. The node binary
([src/bin/aai-bridge-node.rs](../../crates/aai-bridge/src/bin/aai-bridge-node.rs))
is an empty `fn main(){}`. Nothing in `aai-app` or the desktop depends on the
crate: **the application opens no listening port and cannot pair with
anything.** The desktop's Bridge Network screen is a placeholder. This
document did not run the crate's tests.

Everything below describes code as read, not a feature a user has.

## Parts

| Module | Role |
|--------|------|
| [identity.rs](../../crates/aai-bridge/src/identity.rs) | A device is a `DeviceId` plus a static key pair. The private key is held behind a `KeyStore` trait; the public half is in `bridge_local_device` |
| [pairing.rs](../../crates/aai-bridge/src/pairing.rs) | One-time pairing tickets and the mutual proof exchange |
| [transport/noise.rs](../../crates/aai-bridge/src/transport/noise.rs) | Encrypted TCP transport: the Noise XX pattern with X25519, ChaCha20-Poly1305 and BLAKE2s, through the `snow` crate |
| [transport/memory.rs](../../crates/aai-bridge/src/transport/memory.rs) | In-memory transport used by tests |
| [protocol.rs](../../crates/aai-bridge/src/protocol.rs) | Version 1 JSON frames; maximum frame size 1 MiB |
| [grants.rs](../../crates/aai-bridge/src/grants.rs) | What a paired device is allowed to do |
| [peers.rs](../../crates/aai-bridge/src/peers.rs) | Paired devices: pinned key, role, status (`Active`, `Revoked`), grants, last known models and resources |
| [hub.rs](../../crates/aai-bridge/src/hub.rs), [node.rs](../../crates/aai-bridge/src/node.rs), [link.rs](../../crates/aai-bridge/src/link.rs) | The two roles and the shared session |
| [lease.rs](../../crates/aai-bridge/src/lease.rs), [held.rs](../../crates/aai-bridge/src/held.rs) | Task leases on the hub, accepted leases on the node |
| [files.rs](../../crates/aai-bridge/src/files.rs) | File transfer with path confinement |
| [app.rs](../../crates/aai-bridge/src/app.rs) | Traits the application must implement: `TaskExecutor`, `InferenceBackend`, `LogSource` |
| [audit.rs](../../crates/aai-bridge/src/audit.rs) | `bridge_audit` |

Tables are in migration `0012_bridge.sql` (untracked).

## Pairing

As implemented in `pairing.rs`:

1. The hub creates a `PairingTicket`, shown as text of the form
   `AAIB1-XXXXX-...`. It encodes the hub's public key, a code id, a 128-bit
   secret and a checksum.
2. The owner carries the ticket to the node out of band (types or pastes it).
3. The node dials the hub. Because the ticket contains the hub's public key,
   the node can refuse any other responder.
4. Both sides prove knowledge of the secret with HMAC-SHA-256 values bound to
   the encrypted channel, so a proof cannot be replayed on another connection.
5. On success each side stores the other's public key as pinned.

Ticket properties in the code: single use, expiring, invalidated after wrong
proofs, attempts rate-limited, held in memory only (a hub restart cancels
outstanding tickets).

## Authentication after pairing

Every later connection is a Noise XX handshake in which both static keys are
exchanged and checked against the pinned values. The dialling side pins the
key it expects before sending anything sensitive. A device whose record is
`Revoked` is refused.

## What a remote device may do

Only typed requests, each behind a grant, each handled by code the local
application supplies. There is no "run this command" request in the protocol.

| `Capability` | Allows the peer to |
|--------------|--------------------|
| `ReportResources` | Send resource reports. **The only grant in `GrantSet::default()`** |
| `RunTasks` | Be leased tasks, executed through the local `TaskExecutor` |
| `ServeInference` | Answer model requests with its local models |
| `RequestInference` | Ask this device for inference |
| `ViewLogs` | Read the log tail provided by `LogSource` |
| `FileTransfer` | Send files, limited by a `FileGrant`: a root directory, a size cap, whether overwriting is allowed |

Grants are read from the database for each incoming request, so a change
applies to the next request, and refusals are audited (`link.rs`). A grant
record missing a field grants nothing for that field
(`default_grants_are_minimal`).

## What a remote device may not do

By construction of the protocol and the code as read:

- Execute arbitrary commands.
- Write outside the granted file root. Paths must be relative; absolute
  paths, drive letters, UNC paths, `..`, alternate data streams, device names
  and symlink or junction traversal are rejected (`files.rs`).
- Have two results accepted for one task. Each lease carries a fencing token;
  a result is accepted by a single conditional update requiring an active,
  unexpired lease owned by the sender with the current token (`lease.rs`). A
  node also stops working on a timed lease by its own, earlier deadline
  (`node.rs`).
- Reach provider API keys. Nothing in the protocol carries them.

These are statements about the code's intent as documented in its modules and
unit tests. None has been tested across two real machines or a real network,
and no adversarial testing has been done.

## Not built

- A hub listener or node runner in the application; the node binary.
- Any UI for pairing, device lists, grants or revocation.
- Integration tests (`tests/` is empty).
- Implementations of `TaskExecutor` and `InferenceBackend` over the runtime
  and gateway.
- Discovery on the local network; NAT traversal; relays. A node must be able
  to reach the hub's address directly.
- Key rotation and recovery after a lost device beyond revoking its record.
- An OS keystore-backed `KeyStore` was seen as a trait with a feature flag;
  whether the keystore implementation is complete was not verified.

## Before this ships

The security rule it must satisfy is rule 10 in
[../architecture/SECURITY_MODEL.md](../architecture/SECURITY_MODEL.md).
Services behind the Bridge currently trust caller-stated identity; that has to
change before a remote peer can reach them.
