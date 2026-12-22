# Tools

`aai-tools` is the layer through which an agent would act on the machine:
read and write files, run commands, build with cargo, fetch a URL. Every call
goes through one gatekeeper that checks permission, validates arguments,
applies the approval policy, confines file access to a workspace and writes an
audit row.

**Status: Built and tested; reachable from agent runs in tests; not wired into
the application.** The crate was committed on 2026-12-17 (`ac90cd5`), and an
adapter that lets the agent runtime call it followed the same day
(`59ee383`, `RegistryTools` in `aai-workforce`). Tests:
[crates/aai-tools/tests/gatekeeper.rs](../../crates/aai-tools/tests/gatekeeper.rs)
(22), [fs_tools.rs](../../crates/aai-tools/tests/fs_tools.rs) (13), unit
tests in the source, and
[crates/aai-workforce/tests/tools.rs](../../crates/aai-workforce/tests/tools.rs)
(4) for the adapter. Nothing in `aai-app` or the desktop constructs a
registry: a user cannot give an agent tools, and **there is no interface for
approving a held call**.

## Entry points

```rust
ToolRegistry::new(pool)                      // .with_events(bus)
registry.register(tool)
register_builtins(&registry, BuiltinConfig { shell_policy, .. })
registry.specs_for(&permissions)             // tool specs a model may be shown
registry.invoke(&ctx, tool_id, args)         // -> ToolResult
registry.invoke_approved(&ctx, approval_id)  // run a held call after approval
registry.approvals()  registry.audit()
```

Source: [crates/aai-tools/src/registry.rs](../../crates/aai-tools/src/registry.rs).

`ToolContext` carries who is calling and under what limits: `run_id`,
`employee_id`, `task_id`, `company_id`, `workspace`, `permissions`,
`approval_policy`, `emergency_stop` (an `Arc<AtomicBool>`), `cancel`,
`timeout`.

## The gatekeeper

In order, for every `invoke`:

1. The tool must exist. Unknown tools are refused and audited.
2. The caller's `permissions` must contain the tool's permission string.
   Matching is exact; there are no wildcards.
3. Arguments must validate against the tool's JSON schema and size limit.
4. The tool's `assess` step inspects the arguments. It may raise the risk
   level or require additional permissions. It cannot lower either.
5. `ApprovalPolicy::decide(risk, emergency_stop)` returns allow, require
   approval, or deny.
6. If approval is required, the call is stored in `tool_approvals`, an
   `agent_blocked` event is published, and the result says "held".
7. Otherwise the tool runs under a timeout and a cancellation token, with
   file paths resolved through the `Workspace`.
8. An audit row is written to `tool_audit` whatever the outcome.

An approval is bound to a digest of the arguments, the employee and the
workspace. It can be used once.

## Built-in tools

From [crates/aai-tools/src/builtin/](../../crates/aai-tools/src/builtin/).
"Permission" is the string that must be in `ToolContext::permissions`.

| Tool id | Permission | Base risk | Notes |
|---------|------------|-----------|-------|
| `fs.read` | `fs.read` | Low | Line ranges; size cap; refuses binaries; output marked untrusted |
| `fs.list` | `fs.list` | Low | Recursive listing honours ignore rules, never follows links |
| `fs.search` | `fs.search` | Low | Text and regex |
| `fs.write` | `fs.write` | Medium | |
| `fs.edit` | `fs.edit` | Medium | Replaces exactly one match or fails without changing the file |
| `fs.move` | `fs.move` | Medium | Within the workspace |
| `fs.delete` | `fs.delete` | High | Directories need an explicit recursive flag |
| `shell.run` | `shell.run` | Medium | Commands outside the shell policy's known set are High and also need `shell.unrestricted` |
| `cargo.build`, `cargo.test`, `cargo.clippy`, `cargo.fmt` | `build.cargo` | Medium | Classified as external effect |
| `http.fetch` | `http.fetch` | Low | Private and loopback addresses additionally need `http.local` |
| `sys.detect_toolchains` | `sys.inspect` | Low | |

Further permissions: `fs.sensitive` (needed to touch files on the sensitive
deny list such as `.env`, key files and credential stores).

Model-facing names replace the dot with an underscore
(`ToolDescriptor::model_name`: `fs.read` is offered to a model as `fs_read`).

## Workspace sandbox

[crates/aai-tools/src/workspace.rs](../../crates/aai-tools/src/workspace.rs).
Paths are checked lexically and again after canonicalisation; `.git` is
protected against writes; a sensitive-file deny list applies. The module
states its own limits: hard links to files outside the workspace and
time-of-check/time-of-use races are not prevented. This is a path policy, not
an operating-system sandbox, and `shell.run` starts real processes with the
user's privileges; what they do is not confined by the workspace. What the
shell guard does and does not block is listed in
[../architecture/SECURITY_MODEL.md](../architecture/SECURITY_MODEL.md#what-the-shell-guard-does-not-block).

## What the tests assert

Selected from `tests/gatekeeper.rs`:

| Claim | Test |
|-------|------|
| A tool without its permission never runs | `a_tool_without_its_permission_never_runs` |
| A model is shown only tools the employee may use | `models_are_only_shown_tools_the_employee_may_use` |
| Invalid or oversized arguments are rejected before anything runs | `invalid_arguments_are_rejected_before_anything_runs`, `oversized_arguments_are_rejected` |
| An approved call runs exactly once, also under concurrency | `approval_flow_pending_then_approved_runs_exactly_once`, `concurrent_use_of_one_approval_runs_it_once` |
| A rejected request never runs | `a_rejected_request_never_runs` |
| Emergency stop denies everything | `emergency_stop_denies_everything` |
| Timeouts and cancellation stop a running tool | `a_tool_that_overruns_its_timeout_is_stopped`, `cancellation_stops_a_running_tool` |
| Every invocation writes an audit row | `every_invocation_writes_an_audit_row` |
| Sandbox escapes are refused | `sandbox_escapes_are_refused_at_the_gate` |
| A link inside the workspace cannot be used to delete outside it | `fs_tools.rs`: `deleting_a_link_inside_the_workspace_never_touches_what_is_outside` |

## How an agent run gets tools

[crates/aai-workforce/src/tools.rs](../../crates/aai-workforce/src/tools.rs).
`RegistryTools::new(registry, org, workspaces_dir, emergency_stop)` implements
the runtime's `ToolExecutor` and the dispatcher's `RunPreparer`.

1. Before every activation of a run, `prepare` reads the employee's
   `effective_tools` and the company's approval policy from `aai-org` and
   builds a grant: a permission set, a workspace and a policy. Because it is
   rebuilt each time, a permission removed since the last activation is gone.
2. The workspace is a folder per company under the given directory
   (`<workspaces>/<company id>`, or `unassigned`). All employees of a company
   share it.
3. `specs` offers the model only the tools its grant allows. A run with no
   grant has no tools.
4. `execute` calls `ToolRegistry::invoke`. The model's request never
   contributes to the grant.
5. When a call is held for approval the model is told it did not run, and
   told not to retry or work around it. The run continues.

### Mapping organisation tool ids to permissions

Employees hold ids from the organisation's vocabulary
([crates/aai-org/src/tools.rs](../../crates/aai-org/src/tools.rs)); the
gatekeeper checks its own permission strings. `permissions_for` translates:

| Organisation id | Grants |
|-----------------|--------|
| `fs.read` | `fs.read`, `fs.list`, `fs.search` |
| `code.search` | `fs.list`, `fs.search` |
| `fs.write`, `docs.write` | `fs.write`, `fs.edit`, `fs.move`, `fs.delete` |
| `shell.run` | `shell.run`, `sys.inspect` |
| `build.run`, `tests.run` | `build.cargo` |
| `web.fetch` | `http.fetch` |
| `git`, `web.search`, `browser`, `data.analyze`, `image.generate`, `security.scan`, `db.query`, `deploy`, `task.manage`, `message.send` | **nothing** (no tool exists for them) |

`fs.sensitive`, `shell.unrestricted` and `http.local` are never derived from a
role grant (`role_grants_never_yield_elevated_permissions`). No stored
organisation data can grant them, so calls that need them are always refused
for an agent.

Adapter tests: `an_employee_with_write_permission_writes_a_real_file_in_the_company_workspace`,
`a_tool_the_employee_lacks_is_refused_even_if_the_model_asks_for_it`,
`a_high_risk_action_is_held_for_approval_and_does_not_run`,
`role_grants_never_yield_elevated_permissions`. They use a scripted model.

## Known gaps

1. **No approval path.** A held call sits in `tool_approvals`. Nothing in the
   application lists or decides approvals, and the adapter has no method that
   calls `invoke_approved` and returns the result to the run. In practice a
   High-risk action (for example `fs.delete`, which `fs.write` grants) cannot
   be completed by an agent today.
2. **Ten organisation tool ids grant nothing**, including `git` and
   `web.search`, which the built-in company templates assign.
3. **Two vocabularies remain.** The mapping is a table in one function; adding
   a tool means editing `aai-tools`, `aai-org` and `permissions_for`.
4. **Untrusted content is framed as text only.** `aai_runtime::ToolOutput`
   has no `untrusted` field. The adapter passes the registry's
   `render_for_model` text, which wraps untrusted results in an
   `<untrusted_content>` block with an instruction to treat it as data. That
   is advice to the model, not a control; the control is the gatekeeper.
5. **Emergency stop.** The adapter takes an `Arc<AtomicBool>`; nothing passes
   it the flag `AppCore` owns.
6. **Shared workspace.** One folder per company, shared by all its employees
   and runs: file tools are confined to it, not to one task. Work on a
   connected repository happens in a git worktree per task inside that folder
   (`aai-git`'s worktree manager; listed by `aai-app` `dev_workspaces.rs`).
   This separates the work of tasks; it is not a sandbox.
7. **Notification.** The `agent_blocked` payload sent for a held call is not
   recognised as an approval request by the notification mapper
   ([../architecture/EVENTS.md](../architecture/EVENTS.md)).
8. Tools from other crates (`aai-git`, and in progress `aai-mcp`,
   `aai-browser`, `aai-wintest`) are not registered.
9. The grant map is in memory. `finished` removes it at the end of an
   activation; a run executed without going through the dispatcher's
   `prepare` has no tools.
