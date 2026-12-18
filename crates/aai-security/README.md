# aai-security

The human side of AmericanAI's security: who a person is, what they may do,
what was done, and which settings govern it.

| Concern | Type | File |
|---|---|---|
| Who did it | `Actor`, `HumanActor`, `ActorRef` | `actor.rs` |
| Signing in | `SessionAuthority`, `Session`, `AuthMode` | `authority.rs`, `sessions.rs` |
| Users and roles | `User`, `Role`, `CompanyScope` | `users.rs`, `users_api.rs`, `roles.rs` |
| Passwords | Argon2id, lockout, recovery code | `password.rs`, `users.rs` |
| May they? | `authorize`, `Action`, `Resource`, `Decision`, `MATRIX` | `authz.rs` |
| What happened | `AuditLog`, `AuditEntry`, `verify_chain` | `audit/` |
| Settings | `SecurityPolicy`, versions | `policy.rs` |
| Secret hygiene | `redact`, `redact_json`, `find_secrets`, `Secret<T>` | `redact.rs`, `secret.rs` |
| Everything together | `SecurityService` | `service.rs` |
| Agent tool-call grants and hard limits | `GrantPolicy::evaluate`, `HARD_REFUSED` | `grants/` (wiring: `grants/WIRING.md`) |

Not here: tool permissions of AI employees (`aai-tools`), authentication of
remote devices (`aai-bridge`), provider credentials (`aai-gateway::secrets`).
This crate depends only on `aai-core` and `aai-storage`.

## Wiring it up

```rust,ignore
// Once, at startup, in the desktop command layer.
let security = SecurityService::new(db, bus, Arc::new(CredentialManagerKeys::new(secret_store)));
let authority = security.take_session_authority().expect("taken once, here");
security.spawn_event_recorder();

// First run.
if authority.needs_bootstrap().await? {
    let boot = authority.bootstrap_owner(name, password_or_none).await?;
    // boot.recovery_code: show once, never store.
}

// Unlocked mode: the owner session exists from startup.
let (session, token) = authority.start_unlocked_session().await?;
// Locked mode: after the lock screen.
let (session, token) = authority.login(user_id, &password).await?;

// Every command: token -> Session -> Actor, then pass &Actor down.
let session = authority.authenticate(&token).await?;
let actor = session.actor();
security.require(&actor, Action::CompanyDelete, &Resource::Company(id)).await?;
```

`KeyProvider` is two methods (`get`, `set`). Production uses
`SecretStoreKeyProvider` over the app's `aai_gateway::secrets::SecretStore`
(Windows Credential Manager); it only accepts `security.*` entry names, so it
cannot be used to read provider credentials. `MemoryKeyProvider` is tests only
(`cfg(test)` or the `test-support` feature). Held-action approvals and
permission grants go through `SecurityService::decide_approval` and
`authorize_permission_grant`. Wiring: see `INTEGRATION.md`.

## Principals: why an agent cannot be a human

`Actor::Human` wraps `HumanActor`. `HumanActor` has private fields, no public
constructor, no `Default`, no `Deserialize`. It is created in one place,
`Session::actor`, and a `Session` is created only by methods of
`SessionAuthority`: after a password check, from a valid session token, or by
the explicit unlocked mode. `SecurityService::take_session_authority` returns
the authority once per process; it is not `Clone`.

So code that holds an employee id, a tool call, a JSON document or model output
has nothing it can turn into a human actor, and every rule that asks for one
(approvals, policy changes, user management, resume after stop) is out of its
reach by construction. `actor.rs` carries `compile_fail` doctests for the three
ways one might try.

What this does **not** do: it does not stop code *inside this process* that
was handed the `SessionAuthority` or a live `Session`, and Rust privacy is not
a sandbox against `unsafe` or a malicious dependency. The boundary is: give
the authority to the command layer and to nothing that executes on behalf of
an agent.

## Users, roles, sessions

* First run creates the Owner. `None` as credential means
  `AuthMode::Unlocked`: one user, no password, an owner `Session` created at
  startup. It is stored explicitly and never a fallback.
* Additional users (Owner, Admin, Manager, Member, Viewer) need
  `AuthMode::Locked`. Managers are always limited to listed companies; members
  and viewers may be.
* Sessions: 256-bit random token, only `SHA-256(token)` stored; idle timeout
  (default 30 min) and absolute timeout (12 h); revoke one, all of a user's,
  or all. `SecurityService::authorize` re-checks that the session is live, so
  an `Actor` kept from an earlier command stops working when its session ends.
* Re-authentication: the most sensitive actions need the password to have
  been entered within the window (default 5 min). Changing roles ends the
  user's sessions.

### Passwords

`Argon2id(v=0x13, m = 64 MiB, t = 3, p = 1)`, 16-byte random salt per hash,
32-byte output, standard PHC string. Why these numbers: they are the memory
size and pass count of RFC 9106's second recommended parameter set and more
than three times the memory of OWASP's minimum (19 MiB, t=2, p=1). One lane,
because the `argon2` crate runs lanes sequentially unless built with `rayon`;
more lanes would slow the user, not the attacker. Verification recomputes with
the parameters *stored in the hash* (bounded, so a tampered row cannot ask for
gigabytes) and compares in constant time (`subtle`). When `PasswordParams::CURRENT`
is raised, old hashes verify and are replaced at the next successful sign-in.

Lockout: 5 consecutive failures lock for 30 s, doubling with each further
failure, capped at 15 min (all in the policy). The counter and the lock are in
the database, so they survive restarts. Attempts are counted before they are
checked and checked one at a time, so parallel guessing gains nothing.

A **PIN** (6–12 digits) is accepted because people want one. Be clear about
what it is: there are at most 10^12 PINs and usually 10^6. Lockout stops
guessing through the app. It does not stop someone who has a copy of the
database file from trying every PIN against the hash offline, in hours at
most. A PIN keeps a colleague out of an unlocked Windows session; it is not
protection for a stolen disk or a leaked backup.

### Forgotten password

* When a password is set for an owner (first run or `enable_app_lock`) a
  **recovery code** is shown once: 128 random bits as 26 base32 characters.
  Only its Argon2id hash is stored. `recover_with_code` sets a new password,
  ends all sessions, and replaces the code (single use).
* Any other user: someone who may manage them resets their password.
* Owner lost both password and recovery code: **there is no in-app way back,
  and that is deliberate.** No email, no security questions, no hidden reset.
  The data is not lost, because the app lock is not encryption (see below):
  a person with access to the Windows account can restore a backup into a
  fresh installation, or edit the database. We do not ship a tool that does
  that for them, since it would be a tool for everyone else too.

## Authorisation

One pure function, `authorize(policy, now, actor, action, resource)`, and one
table, `authz::MATRIX` (42 actions × 5 roles). Evaluation order:

1. `EmergencyStop` by a human or the system: **allow**, before anything else.
2. Not human: a closed allow-list (`System`: stop, scheduled backup; an AI
   employee: *propose* a task or a hire if the policy permits). The role
   matrix is not consulted, so no edit to it can grant an agent a human
   action.
3. Human: the matrix cell. Unlisted action: deny.
4. Company scope; nobody but an owner manages a user of their own rank or
   above; the policy may raise (never lower) who approves each risk level; a
   package policy of `deny` binds owners too.
5. Re-authentication.

`Decision::RequiresApproval { by }` means "someone with at least this role must
do it". This crate does not queue such requests.

Stop and resume are asymmetric on purpose. Stop: every human role, the system,
no scope, no re-auth, no policy, answered without touching the database, and
`record_emergency_stop` returns `Allow` even if the audit write fails. Resume:
owners and admins, inside the re-authentication window.

## Audit trail

`security_audit` is append-only and tamper-evident.

```text
hash_n = SHA-256( "aai-audit-row-v1\0" || enc(seq) || enc(col_1) || … || enc(col_k) || enc(hash_{n-1}) )
mac_n  = HMAC-SHA-256( key, "aai-audit-mac-v1\0" || hash_n )
```

* `enc` is length-prefixed, so column boundaries cannot be shifted.
* The HMAC key (32 random bytes) lives in the `KeyProvider` (Windows
  Credential Manager), not in the database.
* After every append, `<seq>:<hash>` of the newest row is written to the
  `KeyProvider` as an **anchor**.
* SQL triggers reject every `UPDATE` and every `DELETE` that is not covered by
  a sealed segment. `UNIQUE(prev_hash)` makes a forked chain impossible.

`verify_chain()` reports the first broken link:

| Tampering | Reported as |
|---|---|
| Row edited | `HashMismatch` at that row |
| Row edited and all later hashes recomputed | `MacMismatch` at that row |
| Row deleted | `SeqGap` (or `MissingStart`) |
| Rows reordered / renumbered | `PrevLinkMismatch` or `HashMismatch` at the first moved row |
| Newest rows removed | `Truncated` (the anchor points past the end) |
| Forged archive checkpoint | `SegmentInvalid` |
| Key store lost its key | `UnknownKey` (reported, not hidden) |

If rows were truncated and the app then keeps writing, the next append notices
that the table no longer ends where it did, and writes an
`audit.tamper_detected` entry first. `ChainReport::tamper_alerts` counts them.

Appends run in a `BEGIN IMMEDIATE` transaction (with WAL, a deferred
read-then-write transaction fails with `SQLITE_BUSY_SNAPSHOT` whenever another
connection committed in between) and are retried with backoff while SQLite
reports the database busy. An entry that still cannot be written is an error
for the caller. The event recorder, which has no caller, logs it and puts an
`audit.records_lost` marker in the trail; `ChainReport::recording_gaps` and
`ChainReport::lost_entries` count them.

**Redaction happens before hashing and writing.** `reason` and `details` pass
through `redact` / `redact_json`; the test
`secrets_in_details_and_reasons_never_reach_the_database` feeds API keys,
tokens, URL passwords, JWTs and named passwords in and then searches every
table of the database for them.

**Retention.** Rows are never deleted silently. `seal_segment` exports the
oldest rows as a JSON document and stores a MACed checkpoint (range, boundary
hashes, SHA-256 of the export). `prune_segment` deletes those rows only when
given the SHA-256 of the stored export. The chain continues from the
checkpoint; `verify_segment_export` re-checks an archived file at any time.

**Events recorded automatically** (`spawn_event_recorder`): `EmergencyStop`,
`EmergencyResume`, `AccountConnected/Updated/Removed`, `SettingsChanged`,
`CompanyCreated/Updated/Deleted`, `EmployeeHired/Updated/Retired`,
`ManagerReassigned`. Everything else is operational and stays in the event log.

## Security policy

`SecurityPolicy` (default approval policy, per-risk approver and re-auth,
re-auth actions, session timeouts, lockout, agent autonomy, egress default,
package-install policy) is stored as append-only versions. `set_policy`
authorises (`PolicyChange`: owners, recent password), validates, writes an
audit entry listing every changed setting with old and new value, then stores
the version. The actor is a typed parameter; the document is parsed with
`deny_unknown_fields`. A document that claims an author or an approval is
simply invalid, and from a non-human actor it is refused before it is parsed.

This crate *stores and guards* egress and package-install settings. Enforcing
them is the job of `aai-tools`, `aai-skills` and `aai-mcp`, which read
`SecurityService::policy()`.

## Secret hygiene

* `Secret<T>`: `Debug`, `Display` and `Serialize` print `[redacted]`; zeroized
  on drop; readable only through `expose()`.
* `find_secrets(text)`: known formats (`redact::PATTERNS`, each with its
  source), named values (`password=…`, `"api_key": "…"`), and an entropy
  heuristic.
* `redact(text)`, `redact_json(value)`: replace findings with `[redacted]`.

Provider key formats: vendors document prefixes, rarely lengths. Patterns
therefore match the prefix and a *minimum* length. Each entry in `PATTERNS`
says whether its source is official documentation or an observed convention
(gitleaks / trufflehog). Checked December 2026; note the 2026 change of GitHub
App installation tokens to `ghs_<appid>_<JWT>`, which the pattern covers.

Entropy heuristic, measured by
`tests::redact::entropy_heuristic_error_rates_are_as_documented` on
deterministic corpora:

| Corpus | Result |
|---|---|
| 2,000 benign log-like strings (UUIDs, hashes, identifiers, paths, URLs, versions) | **0.70% flagged** (false positives) |
| 2,000 random secrets, 24–64 chars, base62 / base64 / base64url | **99.10% flagged** (97.60% for 24–31 chars) |
| 500 base64 encodings of ordinary sentences | 99.8% flagged |
| 200 lower-case hex secrets | 0% flagged |

Read the last two rows as limits. Base64 of harmless text looks like a key to
any entropy test and will be redacted. Single-case hex cannot be told from a
hash and is found only by format or by field name. These rates describe these
corpora, not your logs.

Field names: `redact_json` hides whole values under names such as `password`,
`secret`, `token`, `key`, `authorization`. A plain `key` field is hidden too
(the specification asks for it), which costs some readability for key/value
payloads such as `{"key": "ui.theme"}`. Names ending in `_id`, `_ref`,
`_count` and the like, and `public_key`, `max_tokens`, are kept.

## Threat model

**Assets:** the truth of the audit trail; that only humans approve, change
policy and manage users; passwords; secrets that pass through logs.

**Defended against**

| Adversary | What stops them |
|---|---|
| An AI employee (or prompt injection steering one) calling into this crate with any ids or payloads | No path to a `HumanActor`; non-human allow-list; payloads carry no authority |
| A lower-privileged local user of the app | The matrix, scope, rank rule, re-authentication |
| Someone at an unlocked app after the owner walked away | Idle timeout; re-auth window for the sensitive actions |
| Someone guessing a password through the app | Argon2id cost, persisted exponential lockout |
| Someone with a copy of the database file (stolen backup) | No reversible credentials: Argon2id hashes, token digests. Passwords of reasonable strength hold; PINs do not (see above) |
| Someone who edits the database file but cannot read Credential Manager | Hash chain + HMAC + anchor: edits, deletions, reordering and truncation are detected |
| A secret pasted into chat, a tool argument, a URL, an error message | Redaction before the audit write |
| A spreadsheet opening an audit export | Formula cells are defused |

**Not defended against — stated plainly**

* **An attacker with full access to the user's Windows account.** They can
  read the HMAC key and the anchor from Credential Manager and rewrite the
  audit trail undetectably; read the database; attach a debugger; replace the
  binary. Tamper-*evidence* against that attacker needs an anchor they cannot
  reach (a remote log, a TPM-sealed key). Not built.
* **Confidentiality of data at rest.** The app lock is access control in the
  application, not encryption. The database is readable by anyone who can
  read the file. Use BitLocker.
* **Rollback of the whole state.** Restoring an older copy of *both* the
  database and the Credential Manager entries is undetectable.
* **Erasure of history before detection is looked at.** Detection is not
  prevention: a truncated trail is reported as truncated, the removed rows are
  gone. Only off-machine copies (sealed segments stored elsewhere) bring them
  back.
* **Malicious code in this process.** Rust privacy is not a security boundary
  against `unsafe`, a compromised dependency, or code that was given the
  `SessionAuthority`. In-process writers can also bypass the SQL triggers
  (for example by dropping them); the chain then shows the damage.
* **Events that were never published or recorded.** The trail shows what was
  written to it. The bus is lossy for a slow subscriber (a gap is recorded as
  `audit.events_missed`), and bus events carry no actor.
* **Secrets the redactor does not recognise.** Short secrets, single-case hex,
  secrets in unusual encodings or split across fields. Redaction lowers the
  chance of storing a secret; it does not make it safe to log one.
* **Memory.** `Secret<T>` zeroes its own buffer. Copies in the allocator, the
  UI process, swap and crash dumps are out of reach.
* **Timing of "does this user exist".** Local accounts are listed on the lock
  screen anyway; unknown and wrong are the same *error*, not the same time.
* **Denial of service by lockout.** Anyone at the lock screen can lock a user
  for up to 15 minutes at a time. That is the price of lockout.

## Constructions, in one place

| Purpose | Construction | Crate |
|---|---|---|
| Password / PIN / recovery-code storage | Argon2id, per-hash random salt, PHC string | `argon2` |
| Session token | 32 bytes from the OS CSPRNG; stored as `SHA-256("aai-session-token-v1" ‖ token)` | `getrandom`, `sha2` |
| Audit row integrity | SHA-256 hash chain over length-prefixed columns | `sha2` |
| Audit authenticity | HMAC-SHA-256 over the row hash, key outside the database | `hmac` |
| Comparisons of hashes, digests, MACs | constant time | `subtle` |
| Wiping | zeroize on drop | `zeroize` |

Plain SHA-256 is right for session tokens (256 bits of entropy; nothing to
brute-force) and wrong for passwords (hence Argon2id). No encryption is
performed anywhere in this crate.

## Tests

`cargo test -p aai-security --target-dir target/agent-security` (unit tests
live in the crate because they need the crate-private test parameters for
Argon2 and the crate-private actor constructor). The real Argon2id cost:
`cargo test -p aai-security --release -- --ignored current_parameters_cost --nocapture`.
