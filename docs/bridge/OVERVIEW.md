# Bridge

The Bridge links computers the owner controls. In the application (page
Bridge Network) it does one thing: the companies on one PC, the **main**
computer (hub), use the AI models running on another PC (node). The node dials
the hub; the hub never dials a node.

**Status: built, off by default.** `aai_app::bridge` opens a listener only
after the owner turned it on, on one address the owner chose. Tested with two
application instances over loopback TCP
(`crates/aai-app/tests/bridge.rs`). **Two physical computers, a real network
and the question Windows asks were not tested.**

The crate can do more than the application uses: leased tasks, file transfer
and log reading exist in `aai-bridge` and stay off. The page cannot grant them
and the application installs no handler for them. Remote tasks were left out on
purpose: the executor would run on the accounts of the other PC, without the
approvals of the owner there.

## Parts

| Module | Role |
|--------|------|
| [identity.rs](../../crates/aai-bridge/src/identity.rs) | A device is a `DeviceId` plus a static key pair. The private key is held behind a `KeyStore` trait; the public half is in `bridge_local_device` |
| [pairing.rs](../../crates/aai-bridge/src/pairing.rs) | One-time pairing tickets and the mutual proof exchange |
| [transport/noise.rs](../../crates/aai-bridge/src/transport/noise.rs) | Encrypted TCP transport: the Noise XX pattern with X25519, ChaCha20-Poly1305 and BLAKE2s, through the `snow` crate |
| [net.rs](../../crates/aai-bridge/src/net.rs) | Which addresses may be listened on or dialled: private IPv4 and loopback only |
| [transport/memory.rs](../../crates/aai-bridge/src/transport/memory.rs) | In-memory transport used by tests |
| [protocol.rs](../../crates/aai-bridge/src/protocol.rs) | JSON frames, protocol versions 1 to 4; maximum frame size 1 MiB |
| [grants.rs](../../crates/aai-bridge/src/grants.rs) | What a paired device is allowed to do |
| [peers.rs](../../crates/aai-bridge/src/peers.rs) | Paired devices: pinned key, role, status (`Active`, `Revoked`), grants, last known models and resources |
| [hub.rs](../../crates/aai-bridge/src/hub.rs), [node.rs](../../crates/aai-bridge/src/node.rs), [link.rs](../../crates/aai-bridge/src/link.rs) | The two roles and the shared session |
| [lease.rs](../../crates/aai-bridge/src/lease.rs), [held.rs](../../crates/aai-bridge/src/held.rs) | Task leases on the hub, accepted leases on the node |
| [files.rs](../../crates/aai-bridge/src/files.rs) | File transfer with path confinement |
| [app.rs](../../crates/aai-bridge/src/app.rs) | Traits the application must implement: `TaskExecutor`, `InferenceBackend`, `LogSource` |
| [audit.rs](../../crates/aai-bridge/src/audit.rs) | `bridge_audit` |

Tables are in migrations `0012_bridge.sql` and `0123_bridge_pairing.sql`. In the
application the owner side is
[aai-app/src/bridge](../../crates/aai-app/src/bridge/mod.rs), and a linked PC
appears to the rest of the app as a gateway account of kind `paired_device`.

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
6. Both screens show a number computed from the two keys. Until the owner
   confirmed it on a side, that side allows the other nothing. An unconfirmed
   pairing is dropped after ten minutes.

The text the owner copies is `ip:port/AAIB1-...`. Only a private address is
accepted, so a code cannot make the app connect to a host on the internet.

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

## In the application

- The private key is stored in the operating system's credential store, never in
  the database. Pairing codes exist only in memory.
- Using a model on another PC needs two switches: on the main PC "Use its AI
  models here", on the other "Let ... use the AI models on this PC". Both start
  off.
- A node offers only models that run on that very PC: servers on a loopback
  address, without models such a server forwards to a cloud. A model of a third
  PC is never passed on.
- Unlinking cuts the connection first and then updates the database.
- The emergency stop closes the port and every connection on the PC where it is
  engaged. They open again when it is released.
- Every change needs the signed-in owner or an admin (`device.pair`,
  `device.revoke`) and is written to the security log. Connections and refusals
  are in `bridge_audit`.
- AmericanAI adds no firewall rule. Windows may ask when the port opens for the
  first time; private networks are enough.

## Limits

- Home or office network only. No discovery, no NAT traversal, no relay.
- The main PC is found by its address. When the router gives it another one, the
  owner enters it on the other PC (the pinned key stays the same).
- A laptop that gets the same private address in a foreign network listens there
  too. Unknown devices are refused by their key, but the port is visible.
- Answers arrive in one piece, not word by word.
- No key rotation: "Start over" makes a new key and drops all pairings.
- No adversarial testing by a third party has been done.
