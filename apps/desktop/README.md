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
| `pnpm test` | vitest: formatters, event→invalidation mapping, palette, chart maths, turn cache |
| `pnpm lint:tokens` | no colour, px font size or duration literal outside `styles/tokens.css` |
| `pnpm build` | typecheck + production bundle into `dist/` |
| `cargo test` (in `src-tauri/`) | command-layer tests, incl. command list ⇄ capability ⇄ handler agreement |
| `cargo test -p aai-app` (repo root) | conversations, chat turns, activity paging, usage buckets, local probe, preferences |

Build output: `src-tauri/target/release/americanai.exe` and
`src-tauri/target/release/bundle/nsis/AmericanAI_<version>_x64-setup.exe`.

`src-tauri` is excluded from the root Cargo workspace: it has its own
`Cargo.lock` and `target/`.

Environment variables:

- `AMERICANAI_DATA_DIR`: use this folder instead of `%APPDATA%\com.americanai.desktop`
  (development and automated checks; keeps experiments away from real data).
- `AAI_LOG`: log filter, e.g. `debug` or `aai_gateway=trace`.

Data lives in the data folder: `americanai.db` (SQLite) and `logs/americanai.<date>.log`
(daily, 14 kept). API keys are in Windows Credential Manager, never in the database.

## Backend layout (`src-tauri/`)

```
commands.list            the command set: one name per line (single source for permissions)
build.rs                 turns commands.list into `allow-<command>` permissions
capabilities/default.json  what the main window may do: window chrome, event listen, our commands
tauri.conf.json          window (undecorated, custom title bar), CSP, NSIS bundle
src/lib.rs               setup: data dir → logging → AppCore::open → event forwarder → handlers
src/error.rs             ApiError { code, message, provider_kind, retry_after_secs }
src/events.rs            EventBus → webview ("aai://event", "aai://events-lagged")
src/logging.rs           tracing to a rolling file (+ stderr in dev)
src/commands/            accounts, models, chat, usage, activity, settings, system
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
5. No shell, filesystem, HTTP or dialog plugins are installed. Add one only when a
   feature needs it, and scope its permission.

Top-level command arguments are camelCase on the JS side (`accountId`) and snake_case in
Rust (`account_id`); fields inside structs keep their Rust names.

## Frontend layout (`src/`)

```
main.tsx                 providers (React Query, HashRouter), style imports
app/                     the shell
  nav.ts                 ALL 22 areas (id, path, label, icon, hub, status, phase, description) and the hubs
  routes.tsx             routes of live areas
  AppShell.tsx           frame: title bar, sidebar, content, status bar, palette, toasts
  TitleBar.tsx           brand, command search, STOP control, window controls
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
  format.ts, ranges.ts, chart.ts, models.ts, palette.ts, failures.ts, toast.ts, clipboard.ts
components/              shared UI
  ui.tsx                 Button, IconButton, Badge, Status, Field, Switch, Segmented, Page,
                         Panel, Metric, EmptyState, ErrorState, Skeleton, Spinner, Kbd
  Dialog.tsx             Dialog, ConfirmDialog (native <dialog>)
  domain.tsx             account health, capability marks, event presentation
  Toasts.tsx, Logo.tsx
features/<area>/         one folder per area; `<Area>Page.tsx` is the route component
styles/
  tokens.css             design tokens (colour per theme, accents, spacing, type, motion)
  base.css               element defaults, focus ring, scrollbars, reduced motion
  components.css         classes used by components/
  shell.css              title bar, sidebar, status bar, palette, planned state
  features.css           per-area layout
```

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
  (today: conversations, model overrides, manual model registration).
- Mutations live in the screen that uses them and report failure with `toast("error", ...)`
  or inline; nothing is swallowed.
- **No invented data.** A screen shows what the backend returned or an honest empty,
  loading, error or planned state. Unknown values say "unknown"; unknown cost is never
  shown as `$0.00`. No sample rows, placeholder numbers or inert buttons.

**Adding the screen for a planned area** (Companies, Employees, Tasks, ...)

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

**Roadmap phases** shown on planned pages come from `ROADMAP` in `app/nav.ts`. They were
written from the crates that exist today; align that table with the product roadmap when
it is finalised.

## Design brief status

Against the 27 changes in `docs/design/UI_DIRECTION.md` section 5:

- Done: 1 instant hover, 2 retire 11px, 3 new tokens, 4 delayed loaders, 5 tabular numerals,
  6 palette (Enter mark, Ctrl+1..9, counts), 7 chat body 14/22, 8 error reference,
  11 jump to latest, 12 rail + section list, 17 token check.
- Partly: 10 streaming (frame-batched deltas, memoised blocks, held-back syntax, per-block
  fade; not the per-word fade).
- Not started: 9, 13 to 16, 18 to 27. Most need backend that the desktop app does not call
  yet (employees, tasks, approvals, limits); 13 to 16 and 18 are front-end only.

## Security posture

- CSP: scripts and styles from the app only; `connect-src` limited to Tauri IPC. Model
  output is rendered with react-markdown (no raw HTML); links are copied, never navigated;
  remote images are not loaded.
- The capability file grants window controls, event listen/unlisten and the listed
  commands. Nothing else: no shell, fs, http, dialog or process access.
- Emergency stop: `AppCore::ensure_running()` gates every chat turn; engaging it also
  cancels turns in flight. The state is persisted and shown in the title bar at all times.
