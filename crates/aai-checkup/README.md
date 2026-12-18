# aai-checkup

"Check my setup" for AmericanAI: model-free, read-only checks that turn
scattered safety settings and recorded activity into a list of findings.
Idea sources: the "Safety check (doctor)" item in
[docs/research/OPENCLAW.md](../../docs/research/OPENCLAW.md) and the
"model-free health scanner" item in
[docs/research/OPENMAUSBOT.md](../../docs/research/OPENMAUSBOT.md).

**Status: built and tested, not wired.** No application command or screen
uses it yet; see [Wiring](#wiring-into-the-application).

## What it does

```rust
let report = aai_checkup::run_checkup(&db, &CheckupConfig::default(), &CheckContext::from_environment()).await;
```

- Reads the database with read-only `SELECT`s (all in `src/sql.rs`) and the
  public types of the crates that own the data (`aai-org`, `aai-security`,
  `aai-skills`, `aai-bridge`, `aai-runtime`, `aai-backup`). It writes nothing,
  calls no model and touches no file.
- Returns a `Report`: findings sorted most severe first, plus one
  `CheckSummary` per group saying whether it ran.
- Each `Finding` has a stable `id`, `severity` (`info` / `warn` / `high`),
  plain-language `title` and `explanation`, an optional `subject` (the
  company, server, run ... it is about), `details` lines, and an optional
  `fix`.
- A `Fix` is a **descriptor** (`label` + tagged `action`). It is never
  applied here. The application applies it only after the owner clicks, using
  its existing authorised commands. Every fix makes the setup stricter or just
  opens a screen.
- A group that cannot read what it needs (database error, a record that does
  not parse) reports one finding `AAI-xxx-000` "Could not check ...", whose
  explanation starts with `could not check: <reason>`, and its summary is
  `could_not_check`. Partial results of that group are dropped rather than
  shown as if complete; the other groups still run. `Report::all_clear()` is
  true only when every group ran and found nothing.

### Crate boundary exception

`docs/development/CONVENTIONS.md` says no crate queries another crate's
tables. This crate does, deliberately and read-only: a checkup has to see
every subsystem's state at once, and going through each service would need
keys, secret stores and running managers that a diagnostic must not depend
on. Status strings are taken from the owning crates' types where they expose
them (`BackupStatus::as_str`, `EmploymentStatus::as_str`, serde forms of
`VersionState`, `AgentStatus`, `AuthMode`); the MCP literals matched in SQL (`untrusted`, `critical`, `stdio`,
side-effect classes) are pinned by a test against `aai-mcp`'s types. The
remaining literals (`active` Bridge peers, `pending` approvals, `error` /
`timeout` tool outcomes) match the strings `aai-bridge` and `aai-tools`
write, which those crates do not expose as constants. If a migration
renames a column, the affected group reports "could not check" instead of
passing silently.

## Checks

| Id | Severity | Finding | Data read | Fix offered |
|---|---|---|---|---|
| AAI-SEC-001 | warn | App lock off or never set up | `security_state` | open `/settings` |
| AAI-SEC-002 | high | `audit.records_lost` markers in the audit trail | `security_audit` (rows not yet archived) | open `/audit` |
| AAI-SEC-003 | high | `audit.tamper_detected` markers in the audit trail | `security_audit` | open `/audit` |
| AAI-SEC-004 | warn | Security policy lets tools reach any host | latest `security_policy_versions` (default if none) | open `/settings` |
| AAI-SEC-005 | warn | Default approval policy is `allow_within_limits` | same | open `/settings` |
| AAI-SEC-006 | info | Package install policy `allow_verified` | same | open `/settings` |
| AAI-BAK-001 | high | No backup has ever completed | `backup_history` | back up now |
| AAI-BAK-002 | warn | Newest completed backup older than 7 days | `backup_history` | back up now |
| AAI-BAK-003 | warn | The most recent backup attempt failed | `backup_history` | open `/backups` |
| AAI-ORG-001 | warn, high if `shell.run` allowed | Company approval policy `allow_within_limits` ("full access") | `companies.policy` | set policy to `ask_for_high_risk` |
| AAI-ORG-002 | warn | Company hires without the owner's approval | `companies.policy` | require approval for hires |
| AAI-ORG-003 | warn | Non-retired employee with decision authority Critical | `employees.profile` | lower to High |
| AAI-MCP-001 | warn | Employee-callable MCP tool that can change things, not held for per-call approval | `mcp_servers`, `mcp_tools`, `mcp_workforce_approvals` | require approval per call |
| AAI-MCP-002 | info | Enabled local (stdio) server whose launch was never approved | `mcp_servers`, `mcp_launch_approvals` | open `/mcp` |
| AAI-MCP-003 | info | Enabled tool whose definition changed since approval (blocked) | `mcp_tools` | open `/mcp` |
| AAI-MCP-004 | warn | Enabled server whose last error is newer than its last connection | `mcp_servers` (error text not repeated: it is server-supplied) | open `/mcp` |
| AAI-SKL-001 | high | Quarantined package version (files changed after approval) | `skill_package_versions` | switch package off (if on) |
| AAI-SKL-002 | warn | Active third-party version with an invalid signature | `signature` JSON | switch package off |
| AAI-SKL-003 | warn | Active third-party version approved despite high/critical scan findings | `scan` JSON | switch package off |
| AAI-SKL-004 | high | Skill granted filesystem access to a whole drive or a user profile | `granted` JSON | switch package off |
| AAI-SKL-005 | info | Versions waiting for review | `skill_package_versions` | open `/skills` |
| AAI-BRG-001 | high | Paired device may write files into a whole drive or user profile | `bridge_peers.grants` | unpair device |
| AAI-BRG-002 | warn | Paired device with more than resource reports, unseen for 30 days | `bridge_peers` | unpair device |
| AAI-HLT-001 | warn | ≥3 failed runs in 24 h with the same normalised reason | `agent_runs` | open the latest run |
| AAI-HLT-002 | warn | ≥3 failed model calls in 24 h, same account, model and error kind | `model_usage`, `provider_accounts` | open `/accounts` |
| AAI-HLT-003 | warn | ≥3 failed or timed-out calls in 24 h of one tool with one error code | `tool_audit` | open `/activity` |
| AAI-HLT-004 | warn | Run in a working status with no update for 30 min (waiting statuses excluded) | `agent_runs` | open the run |
| AAI-HLT-005 | info | Approvals pending for more than 24 h | `tool_approvals` | open `/reviews` |
| AAI-CST-001 | warn | Task whose recorded cost is ≥5× the median task and ≥ $1 (needs ≥5 priced tasks in 30 days) | `model_usage`, `tasks` | open the task |
| AAI-CST-002 | warn | Recorded cost of a task above the employee's `max_cost_per_task_usd` | `model_usage`, `employees.profile` | open the employee |
| AAI-CST-003 | warn ≥80%, high >100% | Company month-to-date (UTC) recorded spend against `monthly_budget_usd` | `model_usage`, `employees`, `tasks`, `companies` | open `/analytics` |

All thresholds are in `CheckupConfig` (serde, `#[serde(default)]`), so the
Settings page can expose them. Costs are recorded figures only; calls with an
unknown price are counted and reported as such, never estimated. Failure
grouping uses `signature::failure_signature` (ids, numbers, quoted values and
paths replaced), and only that signature and row ids are shown: no transcript,
tool output or server text.

"Whole drive or user profile" (`paths::broad_root`): `C:\`, `D:`, `/`,
`\\server\share`, `C:\Users`, `/home`, `C:\Users\<name>`, `~`,
`%USERPROFILE%`, and the owner's home folder (`CheckContext::home_dir`) or any
folder containing it. Pure string logic; relative labels such as
`workspace/docs` are never broad.

## Not implemented (no real data to check)

| Idea | Why not |
|---|---|
| Bridge listening on a non-loopback address without paired-device auth | The listen address is not stored anywhere; the application has no Bridge listener yet. Every Bridge connection is Noise XX with pinned keys, so "without paired-device auth" has no configuration to detect. When a listener setting exists, check it here. |
| Skills with unmet requirements (programs, environment variables, OS, MCP servers) | `aai-skills` has no requirements model; `compatibility` is free text. Needs OPENCLAW.md idea 7 first. |
| Employees with filesystem roots covering a drive or profile | Employees have no configurable roots: file tools are confined to `<data>/workspaces/<company>` by `aai-workforce`. The same check is done for the two places where roots are configurable (Bridge file grants, skill filesystem grants). |
| Automatic backups switched off | `backup.schedule` exists in `aai-backup`, but the application has no backup scheduler, so the setting describes nothing that runs. Add when the scheduler is wired. |
| Full audit-chain verification (hash, link and MAC breaks) | Needs the audit key from the OS credential store (`SecurityService::audit().verify_chain()`). The application already has `audit_verify`; a Settings page can show its `ChainReport` next to the checkup, or a later version can accept a `ChainReport` as input. Markers (SEC-002/003) are checked here. |
| Spend caps that stop work; per-task limit enforcement | Not enforced anywhere today (`aai-workforce/src/org.rs` documents that `max_cost_per_task_usd` is not routed); CST-002/003 say so in their text. |
| MCP tools whose risk the owner lowered at workforce approval | `risk_overrides` combine with the company approval policy in `aai-workforce::mcp_tool_risk`; reproducing that rule here would duplicate it. MCP-001 reports the policy-level gap instead. |
| Runs that waited long on a queue | No queue-wait timestamps are recorded. |

## Wiring into the application

Not done by this crate (it does not edit other crates). Suggested steps:

1. **`aai-app`**: add `aai-checkup.workspace = true` and a method on `AppCore`:

   ```rust
   pub async fn checkup(&self, config: &CheckupConfig) -> aai_checkup::Report {
       aai_checkup::run_checkup(&self.db, config, &aai_checkup::CheckContext::from_environment()).await
   }
   ```

   Store `CheckupConfig` in `settings` under a key such as `checkup.config`
   (default when absent). Optionally publish an event when the worst severity
   changes so the Home card updates.
2. **Tauri** (`apps/desktop/src-tauri`): a read-only command
   `checkup_run(config: Option<CheckupConfig>) -> Report` in a new
   `commands/checkup.rs`, registered in `lib.rs` and `commands.list`. Any
   signed-in role may run it (it only reads); add it to the capability file
   like the other commands.
3. **Applying a fix**: one command `checkup_apply_fix(fix: FixAction)` that
   requires the owner's session (`state.owner.current().await?.actor()`) and
   maps each action to the existing authorised call, so authorisation and
   audit happen there:

   | `action` | Existing call |
   |---|---|
   | `open_screen` | none: the frontend navigates to `route` |
   | `back_up_now` | `backup_create(actor, None)` (the Backups page may ask for an optional passphrase first) |
   | `set_company_approval_policy` | `admin_update_company` with `CompanyPatch { policy: Some(current policy with approval_policy changed) }` |
   | `require_recruitment_approval` | `admin_update_company`, `recruitment_requires_approval = true` |
   | `set_employee_decision_authority` | `admin_update_employee` with the profile's `decision_authority` set |
   | `require_mcp_tool_approval` | `mcp_set_tool_approval(actor, server_id, tool, true)` |
   | `disable_skill_package` | `skill_package_set_enabled(actor, package_id, false)` |
   | `revoke_bridge_peer` | `aai_bridge::peers::PeerRepo::revoke` (no application command exists yet; hide the button until one does) |

   Re-run the checkup after applying and show the result; never apply a fix
   without the click, and never apply several at once from one click.
4. **Settings page** (`features/settings/SettingsPage.tsx`, section "Safety
   check"): a **Run check** button, the list grouped by severity (high, warn,
   info), each row with title, explanation, details, subject link and the fix
   button (`fix.label`). Show `could_not_check` findings in their own style
   ("Could not check backups: ...") and never as a green state. Show
   "All clear" only when `all_clear()` would be true (every summary `ran`,
   no findings). Optional: a Home card with the count of high findings.
5. Running on a timer (the OpenMausBot "Sentinel" idea) is cheap - every
   query is indexed or bounded - but should be opt-in; show the time of the
   last run (`generated_at`).

## Tests

`cargo test -p aai-checkup`: unit tests for ids, path breadth, failure
signatures and serialisation; integration tests (`tests/`) seed in-memory
databases with the real migrations and check each finding, its absence in the
healthy case, fixes, ordering and "could not check" behaviour.
