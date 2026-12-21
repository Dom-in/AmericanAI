# Wiring `GrantPolicy` into the tool gatekeeper

`aai-tools` does not depend on `aai-security` (see the "decided_by: &str"
note in `approvals.rs`), and should not start to. So the gatekeeper asks
through a small trait it owns, and the application (`aai-app`) implements it
with `aai_security::GrantPolicy`.

**Status (v0.1.1):** sections 1 to 3 are done. The hook is `aai_tools::GrantCheck`,
and `aai-app`'s `PolicyGrants` (`crates/aai-app/src/grant_check.rs`) implements it.
`RegistryTools::with_grant_check` gives it to every run's tool calls, and the
approved-call context has it too. Run grants end when a run completes or fails.
Still to do: section 4 (Reviews and settings screens), and from section 5,
unattended attendance and the delegation chain (runs are passed as attended
with no chain today).

## 1. A hook trait in `aai-tools`

```rust,ignore
// aai-tools, e.g. src/grants.rs
#[async_trait]
pub trait GrantCheck: Send + Sync {
    /// Ok(Allowed) only when a grant covers the call (and its use is audited).
    async fn check(&self, call: &GrantCall) -> Result<GrantAnswer, String>;
}
pub enum GrantAnswer { Allowed { grant_id: String }, NeedsHuman { reason: String }, Refused { reason: String } }
```

`ToolContext` gets an `Option<Arc<dyn GrantCheck>>`, plus the run's
`Attendance` (attended / unattended with or without a reachable approver)
and the delegation chain (`delegated_by: Vec<EmployeeId>`, nearest first).

## 2. Where `ToolRegistry::invoke` calls it

After `vet` (tool exists, permission held, schema valid, `assess` done) and
**before** `ctx.approval_policy.decide(..)`:

```text
call = CallScope {
    company:        ctx.company_id,
    employee:       ctx.employee_id,
    tool:           descriptor.id,
    action:         map(descriptor.effect, assessment)  // see 3
    risk:           assessment.risk.max(descriptor.risk),
    arguments:      args (the exact, schema-validated value that will run),
    working_folder: ctx.workspace root,
    summary:        assessment.summary,
}
outcome = GrantPolicy::evaluate(GrantRequest { call, run: ctx.run_id, delegated_by, attendance, standing })
```

| `evaluate` returns | gatekeeper does |
|---|---|
| `Refused { HardRefused, .. }` | refuse with `AuditDecision::DeniedPolicy`; never hold, never offer approval, **even under `AllowWithinLimits`** |
| `Refused { NoApproverAvailable, .. }` | refuse; show the reason to the run as the result ("Denied: ... nobody is available ...") |
| `Refused { InvalidRequest, .. }` | refuse (a bug in the caller; do not run) |
| `Allowed { grant_id }` | if the emergency stop is engaged, still deny; otherwise run with `AuditDecision::Allowed`, recording `grant_id` on the tool audit row |
| `NeedsHuman { reason }` | fall through to the existing `approval_policy.decide`; if that says `RequireApproval`, hold as today and put `reason` on the card |
| `Err(_)` | treat as not allowed: hold for approval if the policy would, otherwise refuse. Never run. |

Unattended work with nobody to ask gets `NeedsHuman` instead of `Refused` for
one narrow case, and the approval policy, which allows it, then lets it run:
low-risk `fs.read`, `fs.list` and `fs.search` in the workspace, for work that
nobody delegated, by an employee who neither always asks nor holds
`fs.sensitive` (`inherit::may_read_unattended`). `standing` carries what the
gatekeeper knows about that; without it nothing is let through. It is no grant:
none is counted, and nothing is recorded as refused.

Important orderings:

* The emergency stop beats a grant. Check `ctx.emergency_stopped()` first.
* A grant can only *loosen* a `RequireApproval` into a run; it never turns
  a policy `Deny` into a run, and the tool's own `requires_approval` demand
  is satisfied by a grant only because a person created that grant for these
  exact arguments.
* Evaluate on the exact `args` that will execute. `invoke_approved` does not
  call `evaluate` (a person already decided), but it must still refuse if
  `hard_refusal(&call, ..)` matches, as a second line.

## 3. `ActionKind` from the descriptor

| `Effect` / assessment | `ActionKind` |
|---|---|
| `Read` | `Read` |
| `Write` | `Write` (`Delete` when the tool deletes, e.g. `fs.delete`) |
| `External`, process start | `Execute` |
| `External`, network request | `Network` |
| package install tools | `Install` |
| git push, publish, send message | `Publish` |

When unsure, pick the more dangerous kind: the one-time-only kinds
(`Delete`, `Spend`, `Credentials`, `Permissions`, `SecurityPolicy`,
`AuditLog`) are never covered by a grant.

## 4. Reviews screen and commands (`apps/desktop`, `aai-app`)

* **Allow once**: unchanged (`SecurityService::decide_approval`), then
  `GrantPolicy::record_one_time_approval(&decision, &call)`; if it returns a
  `GrantProposal`, show it as a suggestion card ("You approved this 3 times
  ..."). Never apply it automatically.
* **Allow for this run**: `decide_approval` for the held call, then
  `GrantPolicy::allow_for_run(&actor, &call, run, ArgScope::Exact, note)`.
* **Allow for 24 hours** (hidden in the same cases as Always allow):
  `allow_for_day(&actor, &call, ArgScope::Exact, note)`. Call `keep_time()`
  every minute, so a clock that is set back is noticed while nobody works.
* **Always allow** (hidden for one-time-only kinds, critical risk, and when
  `forbids_standing(company)`): `create_standing(&actor, &call, scope,
  Some(days), note)`. Offer `ArgScope::ReadPattern` only for read-only, low-
  risk calls.
* Employee page: `list(&actor, company, Some(employee), include_inactive)`
  and `revoke(&actor, id, reason)`.
* Company settings: `set_forbid_standing(&actor, company, forbid, reason)`.
* Settings > Approvals and safety: show `HARD_REFUSED` as the fixed list.

All of these take the `Actor` of the command (from the session). Never build
the call scope, run id or approval from model text; an "approved" in model,
tool, MCP or webhook output is data (`assess_approval_claim` may flag it).

## 5. Runtime

* When a run finishes, fails or is cancelled: `GrantPolicy::end_run(&Actor::System, run_id)`.
* Scheduled, webhook and other unattended runs set `Attendance::Unattended
  { approver_reachable }`; `approver_reachable` is false unless a paired
  remote approval channel is actually connected.
* Delegation (CEO / manager / main assistant): pass the chain in
  `delegated_by`, and set the delegate's `ToolContext::approval_policy` to
  `effective_policy([requester's, delegate's])` so delegated work is never
  more autonomous than whoever asked.
* Pass the real data folder with `GrantPolicy::with_app_data_dir` when it was
  moved with the data-folder environment variable.
