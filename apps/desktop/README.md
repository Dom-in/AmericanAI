# AmericanAI desktop

The Windows desktop application: Tauri 2 (stable 2.x) + React + TypeScript + Vite.
The Rust side is a thin command layer over `aai-app`'s `AppCore`; all behaviour
lives in the `crates/aai-*` workspace.

## Run and build

Prerequisites: Rust (MSVC), Node, pnpm, WebView2 (present on Windows 11).

```sh
cd apps/desktop
pnpm install
pnpm tauri dev        # app with hot reload; logs to stderr and the log file
pnpm tauri build      # release exe + NSIS installer
```

| Command | What it checks |
|---|---|
| `pnpm typecheck` | `tsc --noEmit`, strict |
| `pnpm test` | vitest: formatters, event→invalidation mapping, palette, chart maths, turn cache, status vocabularies, org-chart layout, task sorting |
| `pnpm lint:tokens` | no colour, px font size or duration literal outside `styles/tokens.css` |
| `pnpm build` | typecheck + production bundle into `dist/` |
| `cargo test` (in `src-tauri/`) | command-layer tests, incl. command list ⇄ capability ⇄ handler agreement and `EVENT_KINDS` ⇄ `aai_core::EventKind` |
| `cargo test -p aai-app` (repo root) | conversations, routed chat turns, activity paging, usage buckets, local probe, preferences; `tests/work.rs`: task work end to end (start, approvals, emergency stop, recovery, reviews) |

Build output: `src-tauri/target/release/americanai.exe` and
`src-tauri/target/release/bundle/nsis/AmericanAI_<version>_x64-setup.exe`.

`src-tauri` is excluded from the root Cargo workspace: it has its own
`Cargo.lock` and `target/`.

Environment variables:

- `AMERICANAI_DATA_DIR`: use this folder instead of `%APPDATA%\com.americanai.desktop`
  (development and automated checks; keeps experiments away from real data).
- `AAI_LOG`: log filter, e.g. `debug` or `aai_gateway=trace`.
- `AMERICANAI_MOCK_SCRIPT` (debug builds only): path to a JSON array of scripted answers
  for Mock accounts, e.g. `[{"tool": "fs_delete", "arguments": {"path": "a.txt"}}, {"text": "Done."}]`.
  Steps are consumed in order by any request to a Mock account, then the mock echoes as
  usual. It exists to exercise tool calls and approvals without a real model.

Trying the app on a computer where the real one is installed: build with
`pnpm tauri build --debug --no-bundle --features test-profile` and set
`AMERICANAI_TEST_PROFILE` to an existing empty folder. `AMERICANAI_DATA_DIR` alone still
shares the Windows credential entries and the browser profile with the installed app; this
build shares nothing: data, logs and browser profile stay in the folder, secrets in memory,
and it looks for no updates, Claude Code, Codex or Discord. It does not start without the
folder, and a release build with the feature does not compile.

Because no keys are kept between starts, a test profile that is started again shows that
the audit trail is damaged, and the log says "audit HMAC key was missing from the key
store; a new key was created". This is expected: the trail from the earlier start was
signed with a key that is gone. The banner says so first. Keys are never written to the
folder to avoid it; start from an empty folder for a clean trail.

Data lives in the data folder: `americanai.db` (SQLite) and `logs/americanai.<date>.log`
(daily, 14 kept), plus `workspaces/<company id>/`, the folder a company's employees
may read and write with their file tools. API keys are in Windows Credential Manager,
never in the database.

If the data folder or the database cannot be opened, the app shows a native error
dialog with the reason and the folder path (`src/startup.rs`) and exits.

## Backend layout (`src-tauri/`)

```
commands.list            the command set: one name per line (single source for permissions)
build.rs                 turns commands.list into `allow-<command>` permissions
capabilities/default.json  what the main window may do: window chrome, event listen, our commands
tauri.conf.json          window (undecorated, custom title bar), CSP, NSIS bundle
src/lib.rs               setup: data dir → logging → AppCore::open → event forwarders →
                         recover interrupted runs → resource watch (30 s) → handlers
src/startup.rs           the error dialog for a start that cannot proceed
src/error.rs             ApiError { code, message, provider_kind, retry_after_secs }
src/events.rs            EventBus → webview ("aai://event", "aai://events-lagged"); notifications → "aai://notification"
src/logging.rs           tracing to a rolling file (+ stderr in dev)
src/commands/            accounts, models, chat, usage, activity, settings, system,
                         companies (+ departments, employees), tasks, work (runs), reviews
                         (approvals, task reviews), notifications
```

Rules for the command layer:

1. **No business logic.** A command parses arguments, calls one `AppCore`/`Gateway`
   method and maps the error. If a command needs logic, add it to `aai-app` with tests.
2. **Errors** cross as `ApiError`. `code` is `CoreError::code()`; provider failures
   also carry `provider_kind` (`rate_limited`, `auth`, `quota_exhausted`, ...).
3. **Secrets are write-only.** No command returns a key; accounts expose `has_secret`.
4. **Adding a command** takes three edits, and a test fails if they disagree:
   the function + `generate_handler!` entry in `src/lib.rs`, a line in `commands.list`,
   and `allow-<command-with-dashes>` in `capabilities/default.json`. Then add the typed
   wrapper to `src/lib/api.ts`.
5. **Approving is a human action.** `approval_approve` and `approval_reject` take no
   actor from the webview. `AppState.owner` (`src-tauri/src/state.rs`) holds the session
   authority of `aai-security`, taken once at startup; each command authenticates the
   session and passes its `Actor` to `AppCore`, which calls
   `SecurityService::decide_approval` (authorise, audit) before the approval store is
   touched. An `Actor::Employee` or `Actor::System` is refused. This build has one local
   owner: the owner account is created on first run and a session is opened at startup.
   The owner can turn on an app lock with a password (Settings); then the app opens on
   the lock screen, locks itself after the chosen idle time (a webview timer, with the
   session also expiring in the backend), and every command except the session and lock
   commands is refused while it is locked (`src-tauri/src/gate.rs`). Engaging the emergency
   stop is recorded in the audit trail; releasing it is authorised and recorded.
   `review_complete` and `review_send_back` work the same way: the session's actor is
   authorised for `task.update` on the task and the review is recorded in the audit trail
   before the task changes (a review the task engine then refuses is recorded as `failed`).
6. No shell, filesystem, HTTP or dialog plugins are installed. Add one only when a
   feature needs it, and scope its permission.

Top-level command arguments are camelCase on the JS side (`accountId`) and snake_case in
Rust (`account_id`); fields inside structs keep their Rust names.

## Frontend layout (`src/`)

```
main.tsx                 providers (React Query, HashRouter), style imports
app/                     the shell
  nav.ts                 ALL 31 areas (id, path, label, icon, hub, status, phase, description) and the hubs
  routes.tsx             routes of live areas
  AppShell.tsx           frame: title bar, sidebar, content, status bar, palette, toasts
  TitleBar.tsx           brand, command search, notifications bell, STOP control, window controls
  NotificationBell.tsx   unread count + popover over aai-comms notifications
  Sidebar.tsx            rail of hubs + the current hub's section list; pinning; Ctrl+B hides the list
  CommandPalette.tsx     Ctrl+K: navigation + actions; Ctrl+1..9 runs the nth result
  actions.ts             cross-screen actions (new conversation, discover all, add mock...)
  shortcuts.ts           global shortcuts (+ the list shown in Settings)
  appearance.ts          applies theme/accent to <html>
lib/                     no JSX; pure or data-layer code, unit tested
  api.ts                 typed mirror of every Rust type + one wrapper per command
  events.ts              query keys + backend event → invalidation mapping
  queries.ts             one React Query hook per backend read; event subscription
  turns.ts               in-flight chat turns (streaming state outside React Query; deltas commit once per frame)
  stream.ts              Markdown block splitting and hold-back of half-typed syntax for live replies
  work.ts                status vocabularies (17 run statuses, task, employment), org-chart
                         layout, task sorting
  company.ts             which company the company-scoped screens show (a view preference)
  format.ts, ranges.ts, chart.ts, models.ts, palette.ts, failures.ts, toast.ts, clipboard.ts
components/              shared UI
  ui.tsx                 Button, IconButton, Badge, Status, Field, Switch, Segmented, Page,
                         Panel, Metric, EmptyState, ErrorState, Skeleton, Spinner, Kbd
  Dialog.tsx             Dialog, ConfirmDialog (native <dialog>)
  domain.tsx             account health, capability marks, event presentation
  work.tsx               Avatar, status marks, CompanyPicker, CompanyGate, RunRow
  Toasts.tsx, Logo.tsx
features/<area>/         one folder per area; `<Area>Page.tsx` is the route component
styles/
  tokens.css             design tokens (colour per theme, accents, spacing, type, motion)
  base.css               element defaults, focus ring, scrollbars, reduced motion
  components.css         classes used by components/
  shell.css              title bar, sidebar, status bar, palette, planned state
  features.css           per-area layout (phase 1 areas)
  work.css               companies, organisation, tasks, board, runs, approvals, bell
```

Live areas beyond phase 1, each on real records only:

| Area | Route | What it does |
|---|---|---|
| Companies | `/companies` | list, create from a template (shows the roster that will be hired) or blank, overview |
| Departments | `/departments` | departments with head and headcount; create |
| Employees | `/employees`, `/employees/:id` | org chart (own tree layout, `lib/work.ts`), filterable list, profile; hire, suspend, reinstate, retire, change manager or department |
| Tasks | `/tasks`, `/tasks/:id` | sortable, filterable list; scheduler suggestions the owner accepts or ignores; create and edit with criteria and dependencies; detail with Start work / Stop, runs, tool calls, timeline |
| Task Board | `/board` | Kanban; pointer drag or the card's Move menu; refused moves stay put and show the reason; moving a task an employee is working on asks first |
| Agents | `/agents`, `/agents/:id` | runs working, held up (with reason and retry) and finished; one run's notes, handovers, tool calls and transcript |
| Reviews | `/reviews` | approval cards (Deny / Allow once, keys J K A D); finished work checked against its criteria, completed or sent back |
| Projects | `/projects` | bodies of work with objectives, milestones and tasks; progress counted from the tasks |
| Planning | `/planning` | the CEO drafts a plan for an objective from the real roster and open work; nothing is created until the owner approves |
| Automations | `/workflows` | templates whose steps this build can run; create (off until switched on), run now, history, held runs to approve or cancel |
| MCP Servers | `/mcp` | add a local or remote server (untrusted), approve launch, list and approve tools, approve for employees; changes to a running server need a restart |
| Skills | `/skills` | installed skill packages (built-ins), switch on or off; which companies and employees may use each |
| Reports | `/reports` | figures computed from records for a period (requests, costs, task outcomes, events); copy as Markdown |
| Audit Log | `/audit` | the tamper-evident audit trail, filterable, with chain verification |
| Backups | `/backups` | encrypted backups now or on a schedule, verify, export, restore (confirmed, with a safety backup first) |

The Employees page also has a **Map** view: the company drawn around its lead, each
person with their status colour, model (only when a run reports one) and open tasks,
with company-wide Start and Stop (both audited). Employee profiles show what they
learned from reviews (lessons, deletable) and the MCP tools and skills granted to them.

Home and the AI Workspace have a collapsible **Today** panel: what needs you (approvals,
reviews, blocked and failed work, runs waiting), what is in progress and what was
finished today, each line linking to where you act. The status bar shows employees
working and items waiting for you.

### Conventions

**Data**

- Components never call `invoke`. They use hooks from `lib/queries.ts`, which call `lib/api.ts`.
- `api.ts` mirrors Rust exactly: same field names, `null` for `Option`, no `any`.
  When a Rust type changes, change the mirror in the same commit. `EVENT_KINDS` mirrors
  `aai_core::EventKind`; unknown kinds from a newer backend still display.
- **No polling.** Queries have `staleTime: Infinity`. The backend pushes every bus event;
  `invalidationsFor` in `lib/events.ts` maps each event kind to the query-key prefixes it
  makes stale. A new screen adds its keys to `queryKeys` and its event kinds to `BY_KIND`.
- An operation that emits **no** backend event must invalidate its own queries on success
  (today: conversations, model overrides, manual model registration). Work screens also
  invalidate on success so the result shows without waiting for the event.
- A handler that starts a request from a controlled `<select>` reads `event.target.value`
  **before** calling `mutate`: by the time the request is built, React has put the saved
  value back in the control.
- Mutations live in the screen that uses them and report failure with `toast("error", ...)`
  or inline; nothing is swallowed.
- **No invented data.** A screen shows what the backend returned or an honest empty,
  loading, error or planned state. Unknown values say "unknown"; unknown cost is never
  shown as `$0.00`. No sample rows, placeholder numbers or inert buttons.

**Adding the screen for a planned area** (Projects, Workflows, ...)

1. Backend: commands in `src-tauri/src/commands/<area>.rs` (see "Adding a command").
2. `lib/api.ts`: types + wrappers. `lib/events.ts`: query keys and the event kinds that
   invalidate them. `lib/queries.ts`: read hooks.
3. `features/<id>/<Area>Page.tsx`, built from `Page`, `Panel`, `.table`, `EmptyState`,
   `ErrorState`, `Skeleton`, `Dialog`. Handle all four states: loading, error, empty, data.
4. `app/routes.tsx`: add the route. `app/nav.ts`: set the area's `status` to `"live"`.
   The rail and list markers, palette hint and planned page update themselves. An area's
   `hub` decides where it appears; a hub with one area shows no section list.
5. Pure logic goes in `lib/` with a `*.test.ts` beside it.

**Design system**

- Hand-written CSS on tokens (`styles/tokens.css`); no UI kit, no utility framework.
  Never hard-code a colour, size or radius in a feature: use a token, or add one.
- 4px spacing grid (`--s1`...`--s12`, plus `--s0` 2px and `--s1h` 6px); type scale
  12/13/14/16/20/28 on Segoe UI Variable (12 is the smallest); Cascadia Mono only for ids,
  URLs and code. Control heights `--h-xs/sm/md/lg` = 22/26/30/36. Radii 3/4/6/10.
- The visual direction is `docs/design/UI_DIRECTION.md`. Section 5 of that brief is the
  backlog; "Design brief status" below records what is done.
- One accent, user-selectable (`[data-accent]`), used for selection, focus and primary
  actions. **Red is reserved** for errors and the emergency stop.
- State is never colour-only: `Status` pairs a shaped dot with a label; capability marks
  differ by icon, border and text for Yes / No / Unknown.
- Every interactive element is keyboard reachable with a visible focus ring; icon-only
  buttons use `IconButton` (label required). Dialogs use the native `<dialog>`.
- Text is not selectable by default (it is an app); add `.selectable` to content the user
  may want to copy (ids, errors, messages).
- Motion: **hover is instant** (no transition on background, colour or border, and hover
  rules sit inside `@media (hover: hover) and (pointer: fine)`). Only position, size and
  appearance animate, with `--d-fast/base/panel/stream` (100/160/220/240 ms) and
  `--ease-out`; nothing exceeds 240 ms. Loaders (`Spinner`, `Skeleton`) stay invisible for
  `--delay-loading` (300 ms). All of it is disabled under `prefers-reduced-motion`.
- Failures show a copyable reference (`ErrorReference`: stable code + classification).
- Both themes must keep WCAG AA contrast; check new colours in light and dark.

**Roadmap phases** shown on planned pages come from `ROADMAP` in `app/nav.ts`; align that
table with the product roadmap when it is finalised.

## Design brief status

Against the 27 changes in `docs/design/UI_DIRECTION.md` section 5:

- Done: 1 instant hover, 2 retire 11px, 3 new tokens, 4 delayed loaders, 5 tabular numerals,
  6 palette (Enter mark, Ctrl+1..9, counts), 7 chat body 14/22, 8 error reference,
  9 status bar working / waiting counts, 11 jump to latest, 12 rail + section list,
  16 notifications bell, 17 token check, 24 org chart + table + profile, 25 Home briefing.
- Partly: 10 streaming (frame-batched deltas, memoised blocks, held-back syntax, per-block
  fade; not the per-word fade). 21 Reviews queue with approval cards (no diff viewer for
  evidence). 22 per-account default model, priority and monthly limit take effect through
  the router (no limit bars, no drag-sorted fallback order; "Group" is a label only).
  23 Task Board and Tasklist (pointer drag plus a Move menu for the keyboard; moves are
  confirmed by the backend, not optimistic).
- Not started: 13 to 15, 18 to 20, 26, 27.

## Security posture

- CSP: scripts and styles from the app only; `connect-src` limited to Tauri IPC. Model
  output is rendered with react-markdown (no raw HTML); links are copied, never navigated;
  remote images are not loaded.
- The capability file grants window controls, event listen/unlisten and the listed
  commands. Nothing else: no shell, fs, http, dialog or process access.
- Emergency stop: one persisted switch, one shared flag. `AppCore::ensure_running()` gates
  chat turns and starting or resuming task work; engaging it cancels turns in flight,
  pauses runs before their next step and makes the tool layer refuse to execute. The state
  is shown in the title bar at all times.
- Tool calls above an employee's authority are held as approval requests. The run waits
  ("Waiting for your approval") until the owner decides; an approved call runs once with the
  recorded arguments and its real output becomes the held call's result, a rejection becomes
  a "REJECTED" result with the reason. Decisions made while the app was closed are picked up
  at startup.
