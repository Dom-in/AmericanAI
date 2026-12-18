# Wiring `aai-security` into the app

For the composition root (`aai-app` / `apps/desktop`). Rule throughout:
**authorise, then audit, then act**. Who is acting is always an `Actor` that
came from a `Session`; never a string, an id from the UI, or model output.

## 1. At startup (once per process)

```rust
// `secrets` is the app's existing Arc<dyn aai_gateway::secrets::SecretStore>
// (KeyringStore::new("AmericanAI") = Windows Credential Manager; the
// in-memory app instance passes its MemorySecretStore here).
let (g, s) = (secrets.clone(), secrets.clone());
let keys: Arc<dyn aai_security::KeyProvider> = Arc::new(aai_security::SecretStoreKeyProvider::new(
    move |name| g.get(name).map_err(|e| e.to_string()),
    move |name, value| s.set(name, value).map_err(|e| e.to_string()),
));
let security = aai_security::SecurityService::new(db.clone(), bus.clone(), keys);
let authority = security.take_session_authority().expect("taken once"); // keep private to the command layer
security.spawn_event_recorder();                    // security-relevant bus events -> audit trail
let report = security.audit().verify_chain().await?; // show a banner if !report.ok
```

* The audit HMAC key and chain anchor are stored as `security.audit.*` in
  Credential Manager. The DB holds no key material. `SecretStoreKeyProvider`
  refuses every name outside `security.*`, so it cannot read provider API keys.
* Do **not** use `MemoryKeyProvider` (it only exists under `cfg(test)` or the
  `test-support` feature; it is not durable).
* Give `authority` (and `Session`s) only to the desktop command layer. Nothing
  that runs on behalf of an AI employee may hold them: that is what makes an
  agent unable to act as a human.

## 2. Sessions

* First run: `authority.needs_bootstrap()` -> `bootstrap_owner(name, credential)`.
  Show `boot.recovery_code` exactly once; never store it.
* Unlocked mode: `authority.start_unlocked_session()` at startup.
  Locked mode: lock screen -> `authority.login(user_id, &password)`.
* Every command: `let session = authority.authenticate(&token).await?; let actor = session.actor();`
  and pass `&actor` down.

## 3. Approving or rejecting a held action

Call the security check **before** the domain store, and use what it returns:

```rust
let held = aai_security::HeldAction {
    kind: "tool_call".into(),
    id: request.id.to_string(),
    company: request.company_id,
    risk: request.risk,
    requires: ApproverRequirement::ByRisk, // Owner for owner-only items (below)
    requested_by: Some(request.employee_id),
    summary: request.summary.clone(),
};
let decision = security.decide_approval(&actor, &held, Verdict::Approve, note).await?; // audited
match tools.approvals().approve(id, &decision.decided_by(), note).await {
    Ok(r) => r,
    Err(e) => { security.record_approval_not_applied(decision, &e.to_string()).await?; return Err(e.into()); }
}
```

* Reject: same with `Verdict::Deny` and `approvals().reject(..)`.
* Recruitment (`aai_org`): `ApprovalRequirement::Owner` -> `ApproverRequirement::Owner`.
  Pass `Approver::Owner` to `Recruiter::execute` **only if**
  `decision.by_owner()`; otherwise refuse.
* Widening an employee's permissions (allowed tools, decision authority):
  `security.authorize_permission_grant(&actor, &PermissionGrant { company, employee, before, after, reason })`
  before applying it in `aai-org` / `aai-tools`.
* Role changes and user management: `security.set_user_role(..)` etc. already
  audit old and new values.

Errors (`SecurityError` converts into `CoreError`):

| Error | Show the user |
|---|---|
| `Denied(reason)` | "You can't do this: {reason}" |
| `RequiresApproval { by }` | "This needs someone with the {by} role." |
| `RequiresReauth` | password prompt -> `authority.reauthenticate(..)` -> retry |
| `SessionInvalid` | back to the lock screen |

## 4. Emergency stop (never blocked)

Engage the stop first (`AppCore::set_emergency_stop(true)`), then
`security.record_emergency_stop(Some(&session) /* or None from the lock screen */, reason)`.
It never fails; if `receipt.audit_error` is set, show it. Resuming needs
`security.require(&actor, Action::EmergencyResume, &Resource::App)`.

## 5. What to show the user

* Pending approvals: summary, risk, requesting employee, company, and who may
  decide (owner-only marked as such).
* After a decision: who decided (`decision.user_id()`), when, and the audit entry.
* Audit view: `security.query_audit(&actor, &query)`; export via
  `export_audit_json` / `export_audit_csv` (both audited).
* A warning banner when `verify_chain()` reports a break or a missing anchor.
* The emergency stop button on every screen, including the lock screen.

## Known gaps outside this crate

`aai_tools::ApprovalStore::{approve, reject}` still accept any `&str`, and
`aai_org::Approver::Owner` is still a plain enum value. They cannot depend on
this crate, so the guarantee holds only if every caller goes through
`decide_approval` first. Today `aai-app/src/work.rs` (approve_tool_call /
reject_tool_call) passes the constant `OWNER` with no actor.
