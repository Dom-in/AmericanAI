# Automation health, pre-checks and model-run caps: wiring notes

For whoever wires `aai-automation` into `aai-app`, `aai-workforce` and the
desktop UI. Nothing here is wired yet outside this crate. Migration:
`crates/aai-storage/migrations/0037_automation_health.sql` (new tables only).

## What the engine now does by itself

| Feature | Behaviour |
|---|---|
| Failure streak | Every run that ends `Failed` adds 1; `Succeeded`/`SucceededSilently` resets it. `Cancelled` and held triggers leave it alone. |
| Incidents | Failures with the same failing step and normalised error (ids, numbers, hex, quoted values masked) are one incident. A success resolves all open incidents of that automation. |
| Pre-checks | `WorkflowSpec::pre_check` runs before the steps of every *unprompted* run. Found something: steps run, with `check.*` in the context. Nothing new: run ends `SucceededSilently`, no step runs. Failed: run ends `Failed` ("pre-check failed: ..."), backoff 15 min doubling to 4 h; while backing off, unprompted triggers are held. Manual runs skip the check. |
| Cursor | A probe's/file's new cursor is committed only when the run succeeds, so items of a failed run are offered again. |
| Daily caps | Runs whose definition has an action with `ActionSpec::uses_model == true` (the default) are model runs. Counted per calendar day in `EngineConfig::day_zone`, per automation (`max_model_runs_per_day`, default `EngineConfig::default_max_model_runs_per_day` = 48) and per company (`set_company_model_cap`, default `default_company_max_model_runs_per_day` = none). Only unprompted runs are refused; manual runs are counted. |
| Model pin | `WorkflowSpec::preferred_model` is stored, versioned, validated (non-empty, <= 200 chars) and exposed as `workflow.preferred_model` in templates and in `AutomationHealth`. The engine never picks a model. |
| Imports | `AutomationService::import(spec)` always saves paused and regenerates a webhook token. Built-in templates (`templates::all()`) now have `enabled: false` in their data. |

Loop protection (own `Workflow*` events, payload run ids, event de-duplication,
hourly cap) is unchanged and runs before any hold.

## Required wiring

1. **Day zone.** In `aai-app/src/lib.rs` set
   `EngineConfig { day_zone: owner_tz.parse::<aai_automation::Tz>()?, .. }`
   so "daily" means the owner's day. Optionally set
   `default_max_model_runs_per_day` / `default_company_max_model_runs_per_day`
   from settings.
2. **Mark model-free actions.** `ActionSpec::uses_model` defaults to `true`
   (unknown = costs model time). In `aai-workforce`'s catalog, call
   `.uses_model(false)` for actions that never wake a model (notifications,
   task creation, assignment, resume/retry queues). `templates::suggested_actions()`
   already does this for the built-in kinds it lists.
3. **Probes.** Implement `aai_automation::CheckProbe` (e.g. `feed.new_items`,
   `github.new_commits`, `http.json_changed`) and pass it with
   `AutomationService::builder(..).probe(Arc::new(MyProbes))`. A probe must be
   deterministic and model-free and must return `Err` for any failure (never an
   empty result). Without a probe, `probe` pre-checks fail visibly with
   "no check probe is installed for '<kind>'". `payload_matches` and
   `file_changed` need no wiring.
4. **Template import path.** Wherever a template/marketplace/shared definition
   is turned into an automation, call `automation.import(spec)` instead of
   `create(spec)` (the app's `automation_create` already forces `enabled = false`;
   switching it to `import` also gets a fresh webhook token).
5. **Model pin to the router.** When an action runs a model (`agent.run`,
   `report.generate`), read the pin either from the params
   (`"model": "{{ workflow.preferred_model }}"` in the definition) or with
   `automation.get_version(ctx.workflow_id, ctx.workflow_version)?.spec.preferred_model`,
   and pass it to the router as a *preference*; fall back as usual when it is
   unavailable. `RunContext` was deliberately not extended (other crates build
   it as a struct literal).
6. **Notifications.** `WorkflowFailed` event payloads now carry
   `failure_streak`, `incident_id`, `incident_new`, `incident_acknowledged`,
   `needs_attention`. Notify the owner when `incident_new` is true (or when
   `needs_attention` first becomes true); stay quiet for repeats of an open
   incident. Held triggers raise no event; they are in health.

## Commands to add (Tauri) and their engine calls

| Command | Engine call | Notes |
|---|---|---|
| `automation_health_summary(company?)` | `health_summary(Option<CompanyId>) -> HealthSummary` | Badges: `needs_attention`, `failing`, `unacknowledged_incidents`. |
| `automation_health(id)` | `health(WorkflowId) -> AutomationHealth` | Detail panel. |
| `automation_incidents(id?, open_only, limit)` | `incidents(..) -> Vec<Incident>` | History incl. resolved. |
| `automation_acknowledge_incident(incident_id)` | `acknowledge_incident(IncidentId, &HumanActor)` | Build `HumanActor::new(owner_name)` **only** from an owner UI request; never from employees/automations. Audit it (`aai-security`). `Conflict` when already resolved. |
| `automation_company_model_cap(company)` / `..._set` | `company_model_runs(c)`, `set_company_model_cap(c, Option<Option<u32>>)` | `Some(Some(n))` cap, `Some(None)` unlimited, `None` back to default. Audit the change. |

`skip_text` in `aai-app/src/automations/mod.rs` is unaffected: holds are not
`SkipReason`s. Show held triggers from `TickReport::held`,
`EventDispatch::held`, `WebhookResult::Held` (HTTP 429), and persistently from
`AutomationHealth::{last_skip_at, last_skip_reason}`.

## UI (Automations screen)

* List row: status chip from `HealthStatus` (`new`, `healthy`, `failing`,
  `needs_attention` = "needs a look", `paused`), failure streak, "last
  success" time, and "held: <reason>" when `last_skip_at` is newer than the
  last run.
* Detail: open incidents (signature, occurrences, first/last seen, last error,
  "Acknowledge" button; after acknowledging show "+N since acknowledged" from
  `occurrences_since_ack`).
* Pre-check card when `check` is present: last outcome (`found`,
  `nothing_new`, `failed`), consecutive failures, "next check after
  <backoff_until>". A failed check is red, never grey "nothing new".
* Model runs: `model_runs.today / model_runs.limit`, resets at
  `resets_at`; company totals from `HealthSummary::companies`.
* Editor: fields `pre_check` (`{"type":"payload_matches","condition":".."}`,
  `{"type":"file_changed","path":"C:\\abs\\path"}`,
  `{"type":"probe","kind":"feed.new_items","params":{..}}`),
  `max_model_runs_per_day`, `preferred_model` (model picker; free text allowed).
  Templates may use `{{ check.items }}`, `{{ check.summary }}`, `{{ check.found }}`.
* Run detail: the pre-check appears as a step record with id `@pre_check`
  (not in the definition graph); render it as "Pre-check" before the first node.
* Imported/template automations arrive paused: show a "Review and switch on" hint.
