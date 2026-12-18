# AmericanAI UI direction (informed by a study of OpenBot)

Written 2026-12-17. Audience: the front-end engineer(s) working in `apps/desktop`.

Sources studied:

- OpenBot repository `openbot-hub/openbot`, shallow clone of `main` at commit `cd9d5cfb73d4154c2e4c48b987d39f44932ce062` (package version 0.92.0), read locally. Nothing from it was run, built or copied into this repository.
- https://openbot.run/ , /guides/openbot-101 and /changelog, through a fetch tool that returns condensed text only.
- AmericanAI `apps/desktop/src` as it stood on the same day (read only; another engineer was editing it).
- The public npm registry, for library versions and licence fields.

How to read the evidence markers:

- **[C]** read directly in the OpenBot code by the author of this brief (file path given).
- **[C2]** read in the OpenBot code by a delegated reader working on the same clone, with file paths; a sample of these was re-checked, the rest was not.
- **[S]** stated in text on openbot.run.
- **[I]** inference.

Everything in section 2 and 3 describes OpenBot in our own words. Pixel and millisecond figures are measurements of how their product behaves; they are facts, not code. Section 4 onwards is AmericanAI's own design.

---

## 1. Licence findings

### 1.1 What the licence is

| Item | Finding | Source |
|---|---|---|
| Repository licence | **PolyForm Noncommercial License 1.0.0**, with two required notices: copyright 2026 Synthetify Labs sp. z o.o., and "for a commercial license, contact" their licensing address | [C] `LICENSE` |
| Root package | `"license": "PolyForm-Noncommercial-1.0.0"`, `"private": true` | [C] `package.json` |
| UI packages | `packages/ui`, `packages/charts`, `packages/telemetry` declare the same licence. `packages/brand` (tokens, logos, icon shapes), `contracts`, `i18n`, `logging`, `team-client`, `user-errors`, `whatsapp` declare no licence field of their own, so the root licence applies to them | [C] `packages/*/package.json` |
| Site footer | "(c) 2026 Synthetify Labs, All rights reserved", plus a link to the same licence | [S] |
| Contributor terms | A CLA file exists (`CLA.md`); not read in detail | [C] file present |

What PolyForm Noncommercial 1.0.0 permits, from the licence text itself [C]: use, changes, new works and distribution **only for a permitted purpose**. Permitted purposes are any noncommercial purpose, personal study/hobby use "without any anticipated commercial application", and use by charities, schools, public research and government bodies. Anyone who receives any part of the software from you must also receive the licence terms and the required notices. There is no permission for commercial use; that needs a separate paid licence from the vendor. The earlier study (`docs/research/OPENBOT.md`) reports that their commercial licence forbids using OpenBot to build a competing product; that clause was not re-read for this brief.

### 1.2 Conclusion

AmericanAI is a product its owner intends to own and potentially sell, and it competes in the same category. **Nothing authored by OpenBot may be reused**: no source code, no CSS, no token file, no icon paths, no avatar/mascot artwork, no logos, no screenshots, no interface wording, no marketplace templates, no sounds, no names of branded features. This holds even for small snippets. Their custom icon set is included in this: the shapes live in `packages/brand/src/icons.ts` with no third-party licence note, so they are OpenBot's own work under the noncommercial licence even where they resemble a public icon family [C2].

What is free to use:

- **Ideas, layout patterns, interaction patterns, behaviours and measurements**, re-implemented from this description. Copyright does not cover these.
- **The third-party libraries and fonts they depend on**, taken from their original publishers under their own licences (table below).
- **Open conventions**: MCP, ACP, `SKILL.md` skill folders.

Working rule for the team: implement from this brief, not with the OpenBot source open beside the editor. The scratch clone used for this study sits outside the repository and should be deleted once this brief is accepted.

This is not legal advice. If AmericanAI is to be sold, have this section reviewed.

### 1.3 Third-party UI dependencies of OpenBot, and whether we can use them directly

Licences in the "Licence" column are the `license` field published on the npm registry on 2026-12-17, or the notice in OpenBot's `NOTICE` file where marked [N]. The upstream LICENSE files themselves were not opened individually.

| What OpenBot uses | Their pinned version | Licence | Usable by us | Note |
|---|---|---|---|---|
| Inter (variable font, `@fontsource-variable/inter`) | 5.3.0 | SIL OFL 1.1 [N] | Yes | We should not use it; see 4.1 |
| Kobalte (`@kobalte/core`), headless components for Solid | 2.0.0-alpha.0 | MIT | Not applicable | Solid only. React equivalents in section 6 |
| `@tanstack/virtual-core` | 3.19.7 | MIT | Yes | Use the React binding |
| `@tanstack/solid-hotkeys` / `@tanstack/hotkeys` | 1.0.0 | MIT | Yes | React binding exists |
| `marked` | 18.4.1 | MIT | Yes | |
| `@speed-highlight/core` (syntax highlighting) | 2.2.3 | CC0-1.0 | Yes | |
| `katex` | 0.19.1 | MIT | Yes | Only if we render maths |
| `mermaid` | 12.4.1 | not checked | Unverified | |
| `solid-sonner` (toasts) | 1.0.0 | MIT (React original `sonner`) | Yes, as `sonner` | |
| `class-variance-authority` | 0.7.1 | Apache-2.0 | Yes | |
| Tailwind CSS | 4.3.5 | not checked | Unverified | We do not need it |
| `@xterm/xterm` | 6.0.0 | not checked | Unverified | |
| `@paper-design/shaders` | 0.0.80 | not checked | Unverified | Decorative; not wanted |
| Charts adapted from bklit-ui; `solid-recharts` | n/a | MIT [N] | The originals yes | Their adapted copies are in `packages/charts` under their licence: not usable |
| Font Awesome Free brand icons (Windows, Linux, Android) | 6.7.2 | CC BY 4.0 [N] | Yes, from Font Awesome, with attribution | |
| LobeHub Icons (model-maker logos) | 1.104.0 | MIT [N] | Yes, from LobeHub | The logos are third-party trademarks regardless of the code licence |
| Blobatar (avatar generator) | 0.2.0 | MIT [N] | Yes in principle | We want our own avatar style |
| Noto Color Emoji subset | n/a | SIL OFL 1.1 [N] | Yes | |

---

## 2. What makes the OpenBot UI feel the way it does

The app was not run and no screenshot was viewed. Descriptions of appearance are reconstructed from stylesheets and component code.

### 2.1 Shell

- **Three nested layers** [C][C2]: a near-black window frame (`#0d0d0d` dark, `#e8e8eb` light); a 52 px icon rail sitting directly on the frame with no fill of its own; and one large rounded "card" (14 px radius, 1 px hairline border, fill `#141414` dark) inset 4 px from the right and bottom window edges and starting 37 px from the top. Sidebar and content both live inside that card, divided by a single hairline. The top 38 px row sits on the frame and holds tabs whose selected shape merges into the card, browser style. (`src/renderer/src/features/window/window.css`, `packages/ui/src/features/window/page-rail.css`, `src/renderer/src/styles/app-shell.css`)
- **Rail** [C2]: 36 px square buttons, 8 px radius, 20 px icons; current page marked by a 10% text-colour tint, not by an accent colour. An 8 px notice dot. Pages can be pinned to and unpinned from the rail; overflow goes to a "More" menu. The bottom of the rail carries live gauges (usage ring per provider, optional CPU/RAM ring), help and settings.
- **Left sidebar** [C]: default 280 px, user-resizable 128 to 400 px, snaps to an 88 px avatar-only strip when dragged under 110 px and back above 118 px; the conversation area is never narrower than 424 px (`src/renderer/src/layout-constants.ts`). Width, collapsed state, pin order and hidden rail items persist in local storage.
- **Right side panel** [C][C2]: a tabbed inspector beside the chat (files, browser, threads, terminal, settings, transcript, sub-agent). Default 360 px, resizable, tabs 96 to 140 px wide, drag to reorder; each chat remembers its own tabs; closing a tab selects its neighbour (`docs/architecture/side-panel.md`).
- **Resizers** [C2]: 16 px invisible hit area, a 1 px line appears on hover or focus, arrow keys move 12 px, Home/End collapse/maximise. Column widths animate over 240 ms except while dragging.
- **Title bar** [C]: macOS hides the title bar and positions the traffic lights; on Windows and Linux the main window keeps the **native frame** (no frameless option is set for it in `src/main/main-window.ts`), with the menu bar hidden and the caption following the chosen theme (`docs/ui-foundation.md`). Minimum window 380 x 480, default 1200 x 820.
- **Extra windows** [C2]: a floating always-on-top "island" for status and a draggable dock of agent avatars, both frameless and transparent.

### 2.2 Navigation model

- No router [C2]. One computed "current page" value picks between the chat workspace and about a dozen full pages (tasks, schedule, workflows, usage, library, dashboard, marketplace, settings, and others); the chat panes stay mounted but hidden while a page shows, so returning is instant (`src/renderer/src/features/window/window-page-context.tsx`, `WorkspaceFrame.tsx`).
- The sidebar is a **list of people-like rows**, not a menu [C2]: 62 px rows with a 46 px avatar, name (15 px, medium), one-line preview (14 px, muted) and time (13 px). Tabs "All / Unread / folders" as 32 px underline tabs. Groups ordered by urgency: waiting for you, unread, pinned, folders.
- Row status lives **on the avatar corner** [C2]: unread count pill, an animated "working" pill, a green done tick, an orange "waiting for you" chip.
- Pages are lazily loaded (about 30 lazy views), and the most likely next page is prefetched a few seconds after start [C2] (`src/renderer/src/lazy-views.ts`).

### 2.3 Density and control scale

- Four control heights [C]: 24 (supporting), 28 (toolbars), 32 (standard), 36 (important), plus 40 for large (`docs/ui-foundation.md`, `packages/brand/src/tokens.css`).
- Buttons [C2]: 8 px radius, 15 px medium label. The primary button is a **light neutral fill with dark text**, not an accent colour; accent blue is rare (links, switches in settings, focus tints).
- Spacing scale [C]: 2, 4, 6, 8, 12, 16, 24, 32 px. No 20.
- The chat is roomy (15/22 text in 22 px-radius bubbles); lists and settings are tighter (13 to 14 px). [C2]

### 2.4 Typography [C]

| Role | Value |
|---|---|
| Sans stack | system UI first (`-apple-system`, `BlinkMacSystemFont`), then Inter Variable, then Segoe UI |
| Mono stack | system monospace (`ui-monospace`, SF Mono, Menlo, Consolas) |
| Sizes / line heights | 12/16, 13/18, 14/20, 15/22, 16/22, 18/24, 24/30; display 32/38 |
| Weights | regular **425** (variable axis, slightly heavier than 400), 500, 600, 700 |
| Letter spacing | body +0.01em; code 0 |
| User options | text weight (380 / 425 / 480), letter spacing, chat text size (14, 15, 16, 18), chat line spacing, custom interface and code fonts [C2] |

The non-standard 425 weight with +0.01em tracking is a large part of the look: slightly sturdier and airier than default system text on dark.

### 2.5 Colour system [C]

Roles and approximate values, from `packages/brand/src/tokens.css` and `tokens-light.css`:

| Role | Dark | Light |
|---|---|---|
| Window frame | `#0d0d0d` | `#e8e8eb` |
| Canvas / sidebar (desktop) | `#141414` | `#f5f5f6` |
| Surface / control | `#212121` | `#ffffff` |
| Raised / control hover | `#242424` | `#fcfcfc` / `#f0f0f2` |
| Control active | `#2a2a2a` | `#e8e8eb` |
| Hairline border | white at 3.5% | near-black at 7% |
| Stronger border | white at 4.5% | near-black at 10% |
| Hover wash | white at 6% | near-black at 5% |
| Text primary / secondary / muted / dim | `#ffffff` / `#dcdcdc` / `#979797` / `#6a6a6a` | `#141414` / `#3a3a3c` / `#6b6b70` / `#8e8e93` |
| Primary action | fill `#f0f0f0`, text `#141414` | inverted |
| Accent (blue) | `#007cf7`, text variant `#42a0ff` | text variant `#0064c8` |
| Success / warning / danger | `#31cf76` / `#ff9412` / `#fd2f3b` | `#1fa85a` / `#f08a00` / `#e8222d`, with darker text variants |
| Soft tints | status colour at 12 to 16% alpha | same |

Characteristics: completely neutral greys (no hue), surfaces separated by 2 to 3% lightness steps rather than visible borders, pure white primary text, borders almost invisible. Shadows exist in dark (popover `0 12px 32px` at 10 to 48% black) and are **removed entirely in light**, where a hairline ring does the work. Each status colour has a separate "text" variant for contrast on light. Chart palette is a separate 8-colour set. Dark is the default; light only overrides values and never adds a token; the switch is an attribute on the root element.

### 2.6 Radius, elevation, layers [C]

- Radius: 4, 6, 8, 12, 14 (cards), 16 (grouped lists), 20, 22 (bubbles), 30 (modals), pill.
- Elevation: cards have no shadow; popovers and menus have one soft ambient shadow plus a 1 px ring; menus are frosted (65% fill, 32 px blur) [C2].
- Z layers as tokens: dropdown 40, popover 60, dialog 100, toast 120, tooltip 240.
- Focus ring: 1 px, in the muted text colour (not the accent).

### 2.7 Iconography [C2]

A custom-drawn set on a 20 px grid, 1.5 px non-scaling stroke, round caps, sizes 12/14/16/20. Many icons carry a small animation that plays when the parent button is hovered; a setting and reduced-motion both turn it off. Agents are represented by generated soft "blob" avatars with faces, and the brand uses plush mascot characters in empty and loading states.

### 2.8 Motion

| What | Duration | Movement | Source |
|---|---|---|---|
| Hover colour | 0 ms (instant), fine pointers only | none | [C] tokens |
| Press | instant | scale 0.96 to 0.99 depending on size | [C2] |
| Fast / normal / slow / overlay | 120 / 160 / 200 / 240 ms | | [C] tokens |
| Standard easing | `cubic-bezier(0.23, 1, 0.32, 1)` (strong ease-out) | | [C] |
| Palette open / close | 160 / 120 ms | 4 px drop, scale 0.98 | [C] `app-shell.css` |
| Menu open | 150 ms | scale from 0.95 | [C2] |
| Modal open / close | 250 / 150 ms | scale 0.96 | [C] `styles.css` |
| Page change | 250 ms | 8 px slide, 3 px blur | [C] |
| Side panel open / close | 400 / 350 ms | slide with 2 px blur | [C] |
| Sliding tab pill | 250 ms | pill glides under labels | [C2] |
| Number change | 500 ms | per-digit roll, 70 ms stagger | [C] |
| Toast in / out | 340 / 220 ms | top-right, 6 s life | [C][C2] |
| Loading indicator | appears only after 400 ms | | [C] tokens |
| Agent activity line | waits 750 ms to show, 500 ms to hide | | [C] tokens |
| Theme switch | about 1.2 s | ripple sweep from the click point | [C2] |

Rules they enforce [C] (`docs/ui-foundation.md`): keep UI animation under 300 ms; hover styles only under `(hover: hover) and (pointer: fine)`; every animation has a reduced-motion guard; durations come from tokens. Keyboard navigation in the palette disables transitions so the highlight never lags behind the keys [C].

### 2.9 Empty, loading and error states [C2]

- New chat: one sentence naming the agent, above a looping, muted demonstration of a question followed by the working indicator.
- Loading: indicators are delayed (400 ms) rather than skeletons; no skeleton screens were found.
- Errors: failures of an action are written into the conversation as an error entry; other outcomes use toasts. Errors carry a short copyable reference code (`packages/user-errors`, `packages/ui/src/error-reference.tsx`). Each chat row has its own error boundary so one bad message cannot blank the thread.
- No servers: a 380 px centred column with three choices in a grouped list.

### 2.10 How agent work is presented

**Messages** [C2] (`packages/ui/src/features/conversation/styles/messages.css`, `primitives.css`): rounded bubbles on both sides, 15/22 text, user bubble slightly lighter. Agent bubbles are capped at about 720 px, widening for code and tables; user bubbles at about half the column. In one-to-one chats there is no avatar or name; group chats add a 32 px avatar and a tinted name. Timestamp and actions (copy, react, read aloud) are invisible until hover.

**Streaming** [C][C2]: text is buffered and released a few whole words at a time every 40 ms; any backlog is drained within about 400 ms (floor 120 characters per second). Each newly released group fades in over 300 ms; older text is plain. The fade survives re-renders because each group's animation is started "in the past" by its age (negative animation delay). Unfinished Markdown syntax is held back so half-typed links never flash. Markdown uses `marked`; finished blocks keep their parsed tokens and only the last, growing block is re-parsed. Code is highlighted only when on screen, and only the tail while streaming. The list follows new content while the reader is within 80 px of the bottom; otherwise a "scroll to latest" control appears.

**Working indicator** [C2]: avatar plus one line of shimmering text that shows the current step; an elapsed timer appears after 5 s; a fixed 52 px slot prevents layout jumps.

**Tool calls** [C2]: not shown as individual cards in the chat. Each turn has one small 24 px row, visible on hover, reading "N steps", with a failed-count badge and total duration. Expanding it shows a plain indented list (13 px rows, max 220 px tall) with error toggles; a separate trace dialog shows a timing waterfall. A preference decides whether steps start expanded (default off). Centred single-line markers record events such as a model switch or a scheduled run.

**Diffs**: none found. No diff viewer or diff library exists in the repository; changed files appear as chips that open a file preview in the side panel [C2]. An open issue asking for a review view is noted in the earlier study.

**Approvals** [C2] (`ConversationPrompts.tsx`): a card up to 540 px wide at the end of the timeline, above the working indicator. Title states the kind of request (run a command, change files, grant permissions, or app and tool name); body shows the working directory and command, file list, or permission lines. Four buttons in rising order of trust: deny, always allow, allow for this request, allow (primary). "Always allow" opens a confirmation explaining that the agent's permission level changes. If the request text was truncated, only deny is offered. Multi-page question cards can be answered with letter keys.

**Queue and steering** [C2]: messages sent while the agent is busy stack in a tray tucked under the top edge of the composer (rows about 29 px, up to 7 visible), reorderable by drag, each with "steer now", "send now", "run in a new thread", edit, delete. The send button turns into stop.

**Multi-agent activity** [C2]: a channel shows overlapping avatars and one sentence naming who is working; sub-agents appear as a group with a "finished of total" ring and one live line each, openable in the side panel; the sidebar shows a working pill on each busy agent's avatar; `Ctrl/Cmd+.` stops all agents.

**Composer** [C2]: a 14 px-radius box, minimum 96 px tall, growing to a third of the window; 28 px round buttons; an add menu, a context-usage meter, voice, send. The model picker lives in the conversation header. A suggested next message appears as ghost text accepted with Tab.

### 2.11 Search, shortcuts, settings, onboarding

**Global search** [C][C2]: 640 px wide, 112 px from the top; a 48 px input row with 15 px text; filter tabs (all, agents, channels, messages, files, routines) with a sliding pill, cycled with Tab; virtualised results in 36 px rows with 28 px section headers and counts; a highlight that glides between rows in 120 ms; `Ctrl+1..9` picks the nth result. It also runs actions (new agent, new channel) and deep-links into individual settings.

**Shortcuts** [C2][S] (`packages/ui/src/features/settings/keyboard-shortcuts.ts`): search `Ctrl+K`; new thread `Ctrl+Shift+O`; new agent `Ctrl+Shift+E`; search in chat `Ctrl+F`; focus composer `Shift+Esc`; back/forward `Alt+Left/Right`; toggle sidebar `Ctrl+B`; show shortcuts `Ctrl+/`; settings `Ctrl+,`; stop all agents `Ctrl+.`; jump to agent `Ctrl+1..9`; zoom `Ctrl+= / - / 0`. Most are user-rebindable; a few are fixed.

**Settings** [C2]: a full page with its own 220 px navigation column, a search field that matches every row's title, description and keywords, and a content column up to 960 px. Rows are 64 px minimum inside 12 px-radius cards: title (15 px medium), description (14 px), control on the right, hairline dividers. Appearance has an unusually deep set of options (theme, fonts, weight, spacing, text size, interface zoom, motion switches).

**Onboarding** [C2][S]: a centred 680 px column with 6 px progress dots (the active one stretches to 22 px), a 32 px heading and one decision per step: language, sign-in, free or subscription provider, then create the first agent with a live avatar preview. The guide then recommends a first task whose result can be checked.

**Usage** [C2]: 34 px concentric rings in the rail, one arc per limit window, with a pace tick; green at 30% or more remaining, orange below 30%, red below 10%; hover shows a 340 px card with a 4 px bar per window, pace line and reset time.

**Notifications** [C2]: no in-app notification centre was found. Attention is carried by the sidebar's "waiting" and "unread" groups, avatar badges, toasts, OS notifications and the floating island. Settings offer a server-by-agent matrix (all / needs me / nothing).

### 2.12 In one paragraph

Neutral, nearly borderless dark surfaces; one rounded content card on a darker frame; a compact 24/28/32/36 control scale; slightly heavy, slightly tracked text; instant hovers with short, strongly eased movement for anything that changes position; everything noisy (timestamps, actions, steps) hidden until hover; agents treated as contacts with status on their avatar; a soft, toy-like personality (blob faces, mascots, animated icons) laid over a disciplined system.

---

## 3. Front-end architecture worth learning from

All [C2] unless marked; translation notes are our judgement.

| Their choice | Where | Translation to React 19 + TanStack Query + Tauri 2 |
|---|---|---|
| **One token file, light as overrides only, root attribute switch.** No colour, font-size, radius or duration literal is allowed outside it; a script fails the build otherwise [C] | `packages/brand/src/tokens.css`, `docs/ui-foundation.md`, `scripts/ui-foundation-check.ts` | We already have `styles/tokens.css` and `[data-theme]`. Add a small check script (or lint rule) that rejects hex colours and raw px font sizes outside `tokens.css` |
| **Headless library reachable only through the app's own UI package** [C] | `packages/ui/src/complex.tsx` | Wrap Radix in `src/components/`; forbid direct imports elsewhere with `no-restricted-imports` |
| **"Which component to pick" rules written down** [C] | `docs/ui-foundation.md` | Add a short equivalent to our repo once the primitives exist |
| **Zero-budget ratchet**: native buttons, hand-made dialogs/menus/tabs, test ids and unreachable CSS classes are counted and may only go down | `scripts/ui-foundation-check.ts` | Same idea as an ESLint config plus a count script |
| **Host pushes, UI never polls**; one event subscription with a tagged union, dispatched in one place | `packages/contracts/src/ipc-agent-events.ts`, `features/agents/agent-event-bridge.tsx` | We already do this (`lib/events.ts` maps events to query invalidations). Keep it |
| **Snapshots plus deltas with a rising revision number**; stale events dropped; an "invalidated" event forces a re-read | `features/conversation/conversation-context.tsx` | For conversations and task state, have Rust attach a revision; apply deltas with `setQueryData` when `revision > applied`, otherwise ignore; on `aai://events-lagged` refetch (we already have that event) |
| **Events only go to windows showing that conversation** | `src/main/renderer-forwarders.ts` | Use a Tauri `Channel` per open thread for token deltas instead of global events |
| **Delta batching at both ends**: backend flushes every 100 ms or 8 KB; renderer applies once per animation frame, falling back to a timer when the window is hidden | `src/backend/agent/delta-buffer.ts` | Coalesce in Rust before emitting; in React accumulate in a ref and commit once per frame |
| **Stable-prefix Markdown**: completed blocks keep identity, only the growing block re-renders | `MarkdownMessageText.tsx` | Split the stream into blocks with `marked`'s lexer and render each block through a memoised component keyed by its raw text. `react-markdown` re-parses everything on every token |
| **Fade-in that survives re-render** via negative animation delay | `RichMessageText.tsx` | Works unchanged in React; it is CSS |
| **Virtualise only past a threshold** (100 rows); paint the newest 10 rows first, then fill upward; measured row heights cached by key | `createChatVirtualizer.ts` | `@tanstack/react-virtual` with `measureElement`; do not virtualise short threads |
| **Bounded memory**: 50 messages kept for chats off screen, 150 while at the bottom of an open one; lexer cache capped | conversation stores | `gcTime` plus trimming of infinite-query pages |
| **Optimistic changes store only the fields they changed**, and roll back only fields the server has not since changed | `queue-optimistic.ts` | Use in `onMutate`/`onError` for Kanban drags and queue edits |
| **Ports**: views never call the bridge directly; each domain has a narrow interface, with a mock implementation for stories and tests; missing capabilities are optional members, and their UI hides | `*-port.ts`, `conversation-runtime.ts` | We have `lib/api.ts` and `hasBackend()`. Splitting `api` per domain with a mock implementation would let screens run in Storybook and in a browser without Tauri |
| **Validation on both sides of the bridge**, shared limits in a contracts package; a test fails when a channel has no handler | `src/main/ipc/*`, `src/preload/*-decoding.ts` | Generate TypeScript types from the Rust command signatures instead of hand-maintaining `api.ts` (tooling choice not verified; see section 7) |
| **One store per concern**, so a screen cannot be loading and errored at once | `docs/architecture/change-rules.md` | TanStack Query gives this for server state; keep UI state in small per-feature stores |
| **Server-scoped subtree is keyed**, so switching server discards everything | `app-providers.tsx` | Key the company-scoped subtree by company id |
| **Stories render real screens; accessibility checks are a failing gate** [C] | `.storybook`, `docs/ui-foundation.md` | Storybook with the a11y addon set to error |
| **No hard-coded UI text** (lint rule) | `tools/ui-foundation/no-hardcoded-ui-text.grit` | Worth adopting only when we localise |
| **Long-task and input-delay counters reported to the host** | `renderer-timing.ts` | `PerformanceObserver` reporting to a Tauri command in debug builds |
| **Errors carry a kind and a safe reference code** | `packages/user-errors` | Our `AppError` already has `code` and `kind`; add a copyable reference in `ErrorState` |

Not worth copying: the signal-based page switch (we have a router and deep links are easier with it); the WebGL theme sweep; separate always-on-top windows; user JSON themes (later, if ever).

---

## 4. Direction for AmericanAI

### 4.0 Identity: where we deliberately differ

OpenBot feels like a friendly messenger for a handful of agents. AmericanAI is a **company operations console**: an owner supervising organisations, budgets, approvals and evidence. Same level of finish, different character.

| Aspect | OpenBot | AmericanAI |
|---|---|---|
| Metaphor | Contacts and chats | Organisation, work and accountability |
| Neutrals | Hue-free grey | Cool blue-grey (as today) |
| Typeface | Inter / Apple system | Segoe UI Variable (native to the platform we ship on); never Inter |
| Primary action | Light neutral fill | Accent fill (cobalt by default, user-selectable as today) |
| Shape | Soft: 8 to 30 px radii, pills, 22 px bubbles | Crisp: 4 / 6 / 10 px, no pills except counters and status dots |
| Agent identity | Blob faces, mascots | Monogram tiles: initials on a role-coloured square with a status dot. No faces, no mascots |
| Messages | Bubbles | Flat, full-width document rows with an author line (as today) |
| Tool calls | Hidden until hover | Always-visible one-line summary; evidence is the product |
| Disclosure | Timestamps and actions on hover only | Timestamps and cost always visible; only secondary actions on hover |
| Borders | Nearly invisible | Visible 1 px lines; tables and boards need structure |
| Motion | Playful (animated icons, hopping dots, theme ripple) | Functional only: position changes and state changes, no decorative loops |
| Window | Native frame on Windows | Custom title bar with search, approvals, notifications and STOP (as today) |
| Safety | "Stop all" is a shortcut | Emergency stop is permanent chrome, with a banner while engaged (as today) |
| Empty states | Mascots and demonstrations | A plain statement of what the area holds and one action (as today's planned pages) |
| Honesty | n/a | Unknown costs say "unknown"; mock output is labelled; planned areas are marked (keep all of this) |

### 4.1 Design tokens (our own values)

Keep the existing palette in `apps/desktop/src/styles/tokens.css`; it is already distinct. Changes and additions only:

**Type**

| Token | Value | Use |
|---|---|---|
| `--font-ui` | unchanged (Segoe UI Variable Text stack) | |
| `--font-mono` | `"Cascadia Mono", "Cascadia Code", Consolas, monospace` | Cascadia ships with Windows 11; put it first |
| `--t-12` / line 16 | 12 px | smallest size. **Retire `--t-11`**: move group labels, palette section headings and footers to 12 |
| `--t-13` / line 20 | 13 px | default UI text (unchanged) |
| `--t-14` / line 22 | 14 px | chat and document body |
| `--t-16` / line 24 | 16 px | panel titles |
| `--t-20` / line 28 | 20 px | page titles |
| `--t-28` / line 34 | 28 px | Home figures only |
| `--w-regular` / `--w-medium` / `--w-strong` | 400 / 500 / 650 | three weights only. Whether WebView2 honours intermediate weights of the system variable font needs a quick visual check; if not, use 400 / 600 / 700 |
| Numerals | `font-variant-numeric: tabular-nums` on every figure, time and count | already used via `.num`; make it the default inside tables and metrics |

**Control heights** (new): `--h-xs: 22px` (chips, counters), `--h-sm: 26px` (title bar, toolbars, dense tables), `--h-md: 30px` (default buttons, inputs, sidebar rows), `--h-lg: 36px` (primary action in dialogs, composer send). One step denser than OpenBot at each level, to suit boards and tables.

**Spacing**: keep the 4 px grid; add `--s0: 2px` and `--s1h: 6px`.

**Radius**: `--r-xs: 3px` (chips, kbd), `--r-sm: 4px` (buttons, inputs, rows), `--r-md: 6px` (cards, menus, Kanban cards), `--r-lg: 10px` (dialogs, palette, content card corner), `--r-full: 999px` (dots and counters only). Today's 3 / 5 / 8 map onto xs / sm-md / lg.

**Elevation**

| Level | Dark | Light |
|---|---|---|
| 0 flat | border only | border only |
| 1 raised (cards being dragged, sticky headers) | `0 1px 2px rgb(0 0 0 / 0.4)` | `0 1px 2px rgb(20 24 32 / 0.08)` |
| 2 popover / menu | `0 8px 24px rgb(0 0 0 / 0.45)` plus border | `0 8px 24px rgb(20 24 32 / 0.14)` plus border |
| 3 dialog / palette | existing `--shadow-pop` | existing |

No blur or translucency.

**Layers**: `--z-sticky: 10`, `--z-dropdown: 40`, `--z-popover: 60`, `--z-dialog: 100`, `--z-toast: 120`, `--z-tooltip: 200`.

**Motion**

| Token | Value | Use |
|---|---|---|
| `--d-instant` | 0 ms | hover background and colour (remove today's 110 ms hover transitions; this is the largest single contributor to a "fast" feel) |
| `--d-fast` | 100 ms | press, focus ring, chevrons, highlight moving between rows |
| `--d-base` | 160 ms | menus, popovers, tooltips, palette, tab indicator |
| `--d-panel` | 220 ms | sidebar collapse, inspector open, dialog |
| `--d-stream` | 240 ms | fade of newly streamed text |
| `--ease-out` | `cubic-bezier(0.2, 0, 0, 1)` | everything entering (our existing curve) |
| `--ease-in` | `cubic-bezier(0.4, 0, 1, 1)` | everything leaving, at about 70% of the enter duration |
| `--delay-loading` | 300 ms | spinners and skeletons do not appear before this |
| `--delay-tooltip` | 400 ms | first tooltip; 0 while moving between adjacent controls |

Nothing over 240 ms. Hover styles inside `@media (hover: hover) and (pointer: fine)`. Keep the global reduced-motion rule in `base.css`.

**Colour additions** (roles; values derived from the existing palette)

- `--bg-selected: color-mix(in srgb, var(--accent) 14%, var(--bg-surface))` for selected rows and cards.
- `--border-subtle: color-mix(in srgb, var(--border) 60%, transparent)` for dividers inside cards.
- A fourth status, `--info` (use `--accent-text`), so that "running" is not shown in green. Status vocabulary, used identically everywhere: neutral = idle/queued, info = working, warn = waiting for the owner, ok = done with evidence, danger = failed/blocked/stopped.
- Role colours for employee monograms: six muted hues, all at the same lightness, chosen so the white initials reach 4.5:1. Assigned by department, not by person.
- Red stays reserved for danger and the emergency stop (existing rule).

### 4.2 Shell layout

```
+--------------------------------------------------------------------------------+
| [A] AmericanAI  Company v |  Search or run a command  Ctrl+K  | Appr 3  Bell  STOP  _ [] X |  40
+----+-----------------+-----------------------------------------+---------------+
|    |                 | Page header: title, tabs, actions   44  |               |
| R  |  Context list   +-----------------------------------------+   Inspector   |
| a  |  (per hub)      |                                         |   (optional)  |
| i  |                 |              Content                    |   tabs        |
| l  |  240, resizable |                                         |   360         |
| 48 |  180-360        |                                         |   280-560     |
+----+-----------------+-----------------------------------------+---------------+
| accounts ok | models | 2 employees working | 3 waiting for you      halted? v0.1 |  26
+--------------------------------------------------------------------------------+
```

- **Title bar (40 px, keep custom)**: add a company switcher after the wordmark; add an approvals counter and a notifications bell before STOP. STOP keeps its place as the right-most control before the caption buttons.
- **Rail (48 px, new)**: replaces the 22-item, 8-group sidebar as the top level. Seven hubs plus Settings at the bottom; 32 px buttons, 18 px Lucide icons, a 2 px accent bar on the left edge for the current hub (our existing active marker), text label in a tooltip and under `Ctrl+B` expanded mode. Hubs: **Home; Company** (companies, departments, employees, org chart); **Work** (task board, task list, projects, workflows, reviews); **Chat** (employee chats, channels, AI workspace); **AI Resources** (accounts, models, local AI, fallback order, bridge); **Build** (repositories, development, testing); **Knowledge** (knowledge base, skills, marketplace); **Insight** (reports, analytics, activity). `nav.ts` stays the single registry: add a `hub` field and derive both levels from it. The "planned" hollow marker stays.
- **Context list (240 px)**: lists the objects of the current hub, not menu items where real objects exist: employees grouped by department in Company; projects and saved views in Work; conversations in Chat; accounts in AI Resources. Rows 30 px with a 20 px monogram or icon; 44 px two-line rows for employees and conversations (name, then current task or last message). Resizable with a 12 px hit area and a visible 1 px line on hover; collapses to hidden (not to an icon strip, since the rail already provides that). Width and collapsed state stored in preferences, as `nav_collapsed` is today.
- **Content**: keep the existing treatment (`.app-main` on `--bg-app` with a rounded top-left corner against `--bg-chrome`). This is our version of the inset card and already distinct from theirs; do not add a fully floating card.
- **Inspector (360 px, new)**: a right-hand panel with tabs, opened by selecting something: a task (details, evidence, activity, discussion), an employee (profile, current work, model policy), a file or diff. Each route remembers its own open tabs. Closing a tab selects its neighbour. `Ctrl+Alt+B` toggles it.
- **Status bar (26 px, keep)**: add "N employees working" and "N waiting for you" (links to Activity and Reviews).
- **Emergency-stop banner**: keep as is, above the content.

Minimum window 960 x 600; below 1180 px the inspector overlays the content instead of pushing it.

### 4.3 Area by area

**Home / overview.** A briefing, not a dashboard of charts. Top: "Needs you" list (approvals, blocked tasks, accounts at their limit), each row actionable in place. Then the existing metric strip, with figures that roll only when they change. Then "Working now": one 44 px row per active employee with monogram, task title, a one-line live step and elapsed time (the working-indicator pattern from 2.10, without shimmer). Then recent activity. Differs from OpenBot, which has no overview of this kind.

**Companies and org chart.** Company switcher in the title bar scopes everything. Org chart as a top-down tree: nodes 200 x 56 px with monogram, name, role, and a status dot using the shared vocabulary; orthogonal connectors in `--border-strong`; departments as labelled bands. Pan and zoom with a fit button; selecting a node opens the employee in the inspector. A table view of the same data is one tab away (keyboard and screen-reader path). OpenBot has no hierarchy at all; this screen is ours alone.

**Agents and agent profile.** In lists, an employee is a two-line row with status on the monogram's corner (the avatar-corner badge idea, drawn as a 8 px dot with a 2 px ring, plus a count chip for "waiting for you"). Profile page header: monogram 40 px, name, role, manager, department, permission preset as a segmented control (Workspace only / Ask first / Full access; default Ask first), and Pause. Tabs: Overview (current task, queue, last results), Work (tasks with evidence state), Model policy (primary model, ordered fallbacks, last switch and reason), Memory and skills, Activity, Settings. `Ctrl+1..9` jumps to the first nine pinned employees.

**Task Board (Kanban).** Columns 288 px wide with a sticky 32 px header (name, count, work-in-progress limit). Cards 6 px radius on `--bg-surface` with a 1 px border: title (13 px medium, 2 lines), then one metadata line with assignee monogram, priority mark, due date and an **evidence indicator** (for example "2 of 3 criteria met"), which is the thing OpenBot cannot show. A card being worked on carries the info-coloured status dot and a single live line of the current step. Drag with optimistic move and field-level rollback (section 3). Keyboard: arrows move focus, `Space` picks up, arrows move, `Space` drops, `Esc` cancels. Selecting a card opens the inspector; the board stays visible.

**Tasklist.** The same data as a dense table: 30 px rows, sticky header, sortable columns, columns for status, title, assignee, project, due, cost, evidence. Virtualised past 100 rows. Group-by (status, assignee, project) with 28 px group headers carrying counts. Saved views appear in the context list. Multi-select with a bulk action bar that replaces the page header actions.

**Projects.** Context list holds projects; the page shows objective, progress as counts by status (a segmented 4 px bar using the status vocabulary, with numbers beside it rather than a percentage alone), budget used, team, and the project's tasks in board or list form (shared components).

**Activity feed.** Keep the durable log. Add: grouping of consecutive events by the same employee on the same task into one expandable row ("Ada, 14 steps, 2 min 10 s, 1 failed"), following the steps-row pattern in 2.10 but **always visible**; day separators; filter chips with counts; unprompted or scheduled output tagged as such. Virtualised.

**Reviews / approvals.** One queue of everything waiting for the owner, ordered by age and risk. Approval card (max 560 px, also rendered inline at the end of the relevant chat and task): who is asking and for which task; the exact action in mono with its working directory, or the file list, or the permission lines; why it needs approval (which rule). Buttons in fixed order: **Deny** (left), then **Allow once** (primary), then a menu for "Always allow this for <employee>" which opens a confirmation stating exactly what changes. If the request is truncated or cannot be shown in full, only Deny is offered. Keyboard: `A` allow once, `D` deny, `J`/`K` next/previous. For task completion reviews, the inspector shows acceptance criteria beside the evidence, with a diff viewer for file changes (which OpenBot lacks).

**Reports.** Document-like pages, max 76 ch measure (our existing reading width): headline figures as tiles, short tables, one chart where a trend matters. Produced by employees on a schedule; each figure links to its source rows. Reuse `UsageChart` and the palette in `lib/palette.ts`.

**AI Resources.** Per account: a row with provider mark, name, health, and **limit bars**: one 4 px bar per limit window with the remaining amount as a number, reset time, and a pace tick showing where usage should be at this point in the window. Colour by remaining share using our status colours (ok at 30% or more, warn below 30%, danger below 10%), always with the number and a text state, never colour alone. Cooldowns show a countdown. **Fallback order** is a drag-sortable list of accounts with position numbers, each row showing its default model in a picker (per-account default model). A read-only "what happens when" line under the list states the router's behaviour in words. Requests with unknown cost stay labelled unknown. A compact ring per account in the status bar is optional later.

**Chat with an employee.** Keep flat messages and the 860 px column; raise body text to 14/22. Add, in priority order: (1) streaming fade and block-level rendering (section 3); (2) a working line under the last message with the current step and elapsed time, shown only after 600 ms, in a fixed-height slot; (3) per-turn **steps summary** always visible as one 24 px row ("12 steps, 48 s, 1 failed") that expands to a list of tool calls, each expandable to input and output; (4) inline approval cards; (5) a queue tray above the composer for messages sent while the employee is busy, with "send now" and remove; (6) the existing model-switch marker generalised to handovers ("Continued by ... because ..."); (7) composer with a 6 px radius, minimum 72 px, attachments, `Enter` to send, `Esc` to stop (existing). The facts line under each reply (tokens, cost, latency) stays always visible: it is part of our identity. No reactions, no read-aloud, no ghost suggestions.

**Settings.** Keep as a page; restructure into a 200 px section list plus a 720 px content column. Sections: General, Appearance, Notifications, Keyboard, Safety and permissions, Data and backup, About. Rows: label (13 px medium) and description (12 px muted) on the left, control on the right, 52 px minimum, grouped in bordered cards. Add a search field that filters rows by label, description and keywords, and register every row in the command palette (deep link). Appearance: theme, accent (existing), interface size (webview zoom 90 to 125%), chat text size. Keyboard: the existing shortcut list, made rebindable later.

**Notifications centre.** OpenBot has none; we add one. A bell in the title bar with an unread count opens a 380 px popover: tabs "Needs you" and "All"; 44 px rows with tone mark, one line of text, relative time; "mark all read"; click navigates. Toasts remain for immediate feedback only (4 s, bottom-right so they never cover STOP) and anything important also lands in the centre. Windows notifications only for "needs you" events while the app is unfocused. A per-company, per-employee level (all / needs me / none) comes later.

**Global search / command palette.** Keep `CommandPalette.tsx`; extend it: scope chips under the input (All, Go to, Employees, Tasks, Conversations, Actions, Settings) cycled with `Tab`; section headings with counts; a highlight that moves between rows in 100 ms and not at all during key repeat; a trailing `Enter` hint on the active row only; `Ctrl+1..9` to pick; recent items when the query is empty; virtualise when results exceed about 50. Width 640, row height 32.

**Emergency stop.** Unchanged in position and behaviour: one click engages, release asks for confirmation. Add: while engaged, the status dots of all employees switch to the danger "stopped" state, and the rail's current-hub bar turns to the danger colour, so the state is visible on every screen even if the banner is scrolled away. Add a softer, separate "Pause all employees" in the palette for non-emergencies. Do not animate or pulse the control.

### 4.4 Shortcuts (ours)

Existing ones stay. Add: `Ctrl+Shift+A` open approvals; `Ctrl+Shift+N` notifications; `Ctrl+1..9` pinned employees; `Alt+Left/Right` back/forward; `Ctrl+F` search within the current view; `Ctrl+/` show shortcuts; `Shift+Esc` focus the composer; `Ctrl+Alt+B` inspector; `Ctrl+= / - / 0` interface size; `G` then a letter for hubs (`G H` home, `G W` work, `G C` chat). `Ctrl+Shift+E` remains the emergency stop; note that OpenBot uses that chord for "new agent", so users coming from it should be told once, in onboarding.

### 4.5 Onboarding (ours)

Four steps in a 640 px centred column with a text step counter ("Step 2 of 4"): connect an AI account (or use a local model); create the first company; hire the first employee from a role template with Ask first selected; run one small, checkable task and finish on the evidence view. No language wheel, no account sign-in, no animated artwork.

---

## 5. Prioritised changes to `apps/desktop`

Observed state: 40 px custom title bar with palette trigger, STOP and caption buttons; a single 228 px sidebar listing 22 areas in 8 groups, 15 of them planned; 26 px status bar; flat chat with conversation list; tokens with cool neutrals, six accents, radii 3/5/8, two durations; hand-written `<dialog>`-based dialogs and palette; `react-markdown` for replies; no virtualisation; no approval, steps, queue, inspector or notification components yet.

**Small (hours each)**

1. Make hover instant: remove `transition` on background/colour from `.nav-item`, `.window-btn`, `.palette-trigger`, `.stop-control`, buttons and rows; keep transitions for position and size only. Wrap hover rules in the fine-pointer media query.
2. Retire `--t-11`; move its users to 12 px (`.nav-group-label`, `.palette-section`, `.palette-foot`).
3. Add the control-height, layer, elevation and motion tokens from 4.1; put `Cascadia Mono` first in `--font-mono`.
4. Add the 300 ms loading delay to `Spinner` and `Skeleton` so fast responses never flash a loader.
5. Add `tabular-nums` by default to `.table`, `.metric-strip` and `.msg-facts`.
6. Palette: `Enter` hint on the active row only; disable transitions during key repeat; `Ctrl+1..9`.
7. Raise chat body to 14/22 in `.msg-body`.
8. Add a copyable error reference to `ErrorState` and the chat failure block (we already have `code` and `kind`).
9. Status bar: add "working" and "waiting for you" counts as soon as the backend exposes them.

**Medium (days each)**

10. Streaming quality in `WorkspacePage`/`MessageView`: commit deltas once per animation frame; split replies into Markdown blocks and memoise finished blocks; fade new text with the negative-delay technique; hold back unfinished syntax.
11. Stick-to-bottom: keep the 80 px rule already in `WorkspacePage.tsx`, add a "jump to latest" button and preserve position when older messages load.
12. Two-level navigation: add `hub` to `nav.ts`, build the 48 px rail and the contextual list; keep pinning. This removes the long list of planned items from permanent view.
13. Wrap a headless library for Dialog, Menu, Popover, Tooltip, Tabs, Select in `src/components/`, and forbid importing it elsewhere. Replace the hand-rolled dialog focus handling.
14. Resizable, persistent panel widths for the conversation list and the new context list.
15. Settings restructure with row search and palette deep links.
16. Notifications bell and popover, fed by the existing event stream (`aai://event`).
17. Token lint: a check that fails on hex colours and raw font sizes outside `tokens.css`.
18. Virtualise Activity and the Models table past 100 rows.

**Large (a week or more each, aligned with backend phases)**

19. Inspector panel with per-route tabs.
20. Chat agent presentation: working line, steps summary with expandable tool calls, inline approval card, queue tray.
21. Reviews queue with approval cards and a diff viewer for evidence.
22. AI Resources: limit bars with pace, drag-sortable fallback order, per-account default model.
23. Task Board and Tasklist on shared components; Kanban with keyboard drag and optimistic moves.
24. Org chart with tree layout and table alternative; employee profile.
25. Home briefing ("Needs you", "Working now").
26. Split `lib/api.ts` into per-domain ports with mock implementations; Storybook with the accessibility gate; generated types from Rust.
27. Onboarding flow ending on a checkable first task.

Coordinate items 12, 13 and 19 with the engineer currently editing `apps/desktop/src`, since they touch `AppShell.tsx`, `Sidebar.tsx` and the stylesheets.

---

## 6. Libraries worth adopting (React)

Version and licence are the `latest` entry on the npm registry on 2026-12-17. The licence column is the registry's `license` field; open each package's LICENSE file before adding it.

| Need | Package | Version | Licence | Note |
|---|---|---|---|---|
| Accessible dialogs, menus, popovers, tooltips, tabs, select | `radix-ui` | 1.9.0 | MIT | Wrap in `src/components/`. Alternative: `@base-ui/react` 1.9.0 (MIT). Pick one |
| List virtualisation | `@tanstack/react-virtual` | 3.15.3 | MIT | Activity, task list, long threads, palette results |
| Stick-to-bottom chat scrolling | `use-stick-to-bottom` | 1.1.6 | MIT | Optional; our 80 px rule may be enough |
| Streaming Markdown lexing | `marked` | 18.4.2 | MIT | For block splitting. We keep `react-markdown` 10 for rendering each finished block |
| Alternative streaming Markdown renderer | `streamdown` | 2.8.3 | Apache-2.0 | Not evaluated hands-on |
| Syntax highlighting | `shiki` | 4.6.1 | MIT | Or `@speed-highlight/core` 2.2.3 (CC0-1.0), much smaller, which is what OpenBot uses |
| Diff viewer | `@git-diff-view/react` | 0.1.8 | MIT | Alternatives: `react-diff-viewer-continued` 4.4.0 (MIT), `@pierre/diffs` 1.7.3 (Apache-2.0). Evaluate bundle size and virtualisation before choosing |
| Kanban and sortable lists | `@dnd-kit/core` + `@dnd-kit/sortable` | 6.3.1 / 10.0.0 | MIT | Has keyboard dragging. The newer `@dnd-kit/react` is 0.5.4, pre-1.0 |
| Resizable panels | `react-resizable-panels` | 4.27.5 | MIT | Sidebar, inspector |
| Org chart canvas | `@xyflow/react` | 13.1.0 | MIT | Pan, zoom, custom nodes |
| Tree layout for the org chart | `d3-hierarchy` | 3.1.3 | ISC | Or `@dagrejs/dagre` 3.1.5 (MIT). **Avoid `elkjs`** (EPL-2.0 OR GPL-3.0-or-later) |
| Shortcuts with rebinding | `@tanstack/react-hotkeys` | 1.0.1 | MIT | Only when we make shortcuts rebindable; `app/shortcuts.ts` is fine until then |
| Row-level error boundaries | `react-error-boundary` | 6.1.7 | MIT | |
| Icons | `lucide-react` | 1.94.0 | ISC | Already in use (^1.93). Keep; do not redraw OpenBot's set |
| Component stories and a11y gate | `@storybook/addon-a11y` | 11.0.7 | MIT | With Storybook itself |
| Command palette | `cmdk` | 1.1.1 | MIT | Not needed: keep our own `CommandPalette.tsx` |
| Toasts | `sonner` | 2.0.8 | MIT | Not needed: keep `Toasts.tsx` |
| Animation | `motion` | 15.0.3 | MIT | Not needed: CSS transitions and the View Transitions API cover section 4.1 |
| Charts | `recharts` | 3.11.3 | MIT | Not needed while `UsageChart.tsx` suffices |
| Fonts | system Segoe UI Variable and Cascadia Mono | n/a | ship with Windows 11 | No bundling needed. If a bundled mono is wanted: `@fontsource-variable/jetbrains-mono` 5.3.1 (OFL-1.1) |

---

## 7. Not verified

- OpenBot was not installed or run, and no screenshot or video was viewed. The site returned condensed text only (no HTML, CSS or images), and only the first part of the changelog. All statements about appearance are reconstructed from stylesheets and component code and may differ from what renders.
- Claims marked [C2] come from delegated reading of the same clone; a sample (window options, the content card, the stream-fade element, absence of a diff component, rail width) was re-checked directly, the rest was not.
- The upstream LICENSE files of third-party libraries were not opened; licences are the npm registry field or OpenBot's `NOTICE` file. Licences of `mermaid`, Tailwind CSS, `@xterm/xterm` and `@paper-design/shaders` were not checked.
- OpenBot's commercial licence terms and CLA were not re-read for this brief.
- Whether OpenBot's renderer detects missed revisions (it appears only to drop stale ones), whether its thumbnail placeholders are used on desktop, and the light-theme values of its transparent-window mode.
- Whether the installed Segoe UI Variable renders intermediate weights (500, 650) in WebView2.
- The right tool for generating TypeScript types from our Rust commands: the npm package named `tauri-specta` is at 0.0.2 and the Rust-side crate was not checked.
- None of the recommended libraries was installed or tested against React 19.3 in this repository.
- Contrast of the proposed new colour roles (monogram hues, `--bg-selected`) has not been measured; check each against WCAG AA when the values are chosen.

## 8. Ideas from a comparable app (owner's screenshots, 2026-12-18)

The owner shared two screenshots of a friend's comparable desktop app. They are
used as ideas only: no code, assets or wording are copied.

**Team map.** A company or team page has a "Map" view next to Chat, Tasks,
Agents and Log:
- The owner ("You") sits at the top, the lead or CEO in the centre, and every
  employee is placed radially around the lead, joined by lines.
- Each node shows initials, name, status word and the model it currently runs on.
- A coloured ring or dot shows the status, and a small badge counts the
  employee's open tasks.
- A legend maps the colours: working, waiting for your OK, ready, error, off.
- Zoom controls and a hint line, e.g. "The team is off. Press Start at the top right."
- A single Start / Stop button for the whole team in the page header.

For us this is a view over the existing org data (`org_view`, `agent_runs`,
task counts) with the 17 agent statuses grouped into those five colours.
Larger companies need the hierarchy (lead → department heads → staff), not
one flat ring.

**Today panel and main assistant.** The main chat is with one top-level
assistant that delegates to teams and reports back in plain language:
"Sent to team X … queued, I'll tell you when the answer comes", then the summary.
A right-hand "Today" panel shows:
- Needs you: questions, errors and approvals, with an empty state that says nothing is waiting.
- In progress: what is running now.
- Done today: a count and the list of finished tasks.

The left sidebar lists the main assistant and each team as conversations,
with their status (off, ready, waiting for a task). "Pause automation" sits
in the chat header.
