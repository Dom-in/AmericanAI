# Missing-tool popup

When a project needs a tool that is not installed (Rust, the .NET 8 SDK, Node,
PowerShell, Git ...), a dialog says so: "You're missing Rust", what needs it
("AmericasM's checks use cargo"), and exactly what would be installed: the
package, its publisher, the exact command, and where the install recipe came
from. Two buttons: **Download** and **Cancel**, plus a small **Remind me later**.

Not mounted anywhere yet. It never calls Tauri itself: everything goes through
the `PrereqApi` prop, and nothing is shown until that adapter answers.

## Files

| File | What it holds |
|---|---|
| `types.ts` | `MissingPrereq`, `Assignee`, `AssigneeOption`, `InstallRequest`, `InstallStatus` and the `PrereqApi` adapter interface |
| `logic.ts` | Pure logic: queue, "Remind me later" rules, status transitions, poll back-off, wording, focus-trap index |
| `PrereqPopup.tsx` | `PrereqPopup` (loads through the adapter, owns state and polling) and `PrereqDialog` (the dialog for one tool) |
| `prereq-popup.css` | Styles, tokens only; builds on the shared `.dialog` classes |
| `logic.test.ts`, `PrereqPopup.test.ts`, `fixtures.test-data.ts` | Tests and their fixtures (fixtures are never imported by the popup) |

## Behaviour

- **Cancel** (also Esc and the X) only closes. Nothing is sent to the backend. That tool is not offered again until the app restarts.
- **Remind me later** calls `dismissPrereq(id, now + 24 h)`. The popup also hides it locally at once, so it stays hidden even if the backend list is a moment behind. A `dismissed_until` that is not a valid date hides nothing.
- **Download** (only when `winget_available`) shows who should do it: "Company boss (default)" or an employee from `listAssignees`. Employees who cannot install are listed but disabled, with the reason. There is an optional "I accept the licence terms" tickbox (sent as `acceptLicence`); ticking it changes the command shown to the one that will really run, with `--accept-package-agreements --accept-source-agreements` (`commandFor`: the backend's `command_with_licence` when present, else those flags appended, as `InstallRecipe::argv` does) and a note that Windows may ask for administrator permission. The confirm button reads "Ask Ada to install it".
- After confirming, the dialog shows the backend's status, polled through `installStatus`: waiting for the employee, then installing, then installed (with the version the tool reports) or failed (with the error and a **Show details** toggle for the log). It says "installed" only when the backend reports `installed`. Updates for another request, updates that go backwards (installing to waiting), updates older than the one shown, and anything after a final state are all ignored. A failed poll keeps the last state, says "Could not get the latest status. Trying again." and backs off (2 s doubling, at most 30 s). **Hide** closes the window and stops polling, but the install carries on in the backend. **Try again** after a failure goes back to the assignee step.
- **When winget is unavailable**, Download becomes **Open download page**. It calls `openDownloadPage(id)` so the backend opens the publisher's official `fallback_url`. Nothing downloads automatically. With no `fallback_url` either, only Cancel is offered, with a line saying to install it by hand.
- The recipe URL and download page are shown as selectable text, never as links, so a click cannot move the app's webview.

### Several missing tools: one dialog at a time

Missing tools are queued, in the backend's order (most needed first), and the
header says "Missing tool 1 of 3". I chose this over one dialog listing them all because:

- each tool has its own publisher, command, licence and administrator prompt, and the owner should read those for one tool at a time before approving it;
- a list would need its own assignee picker, licence tick and live status for every row, which makes a crowded dialog that is hard to use from the keyboard;
- Cancel, Remind me later and Esc then always mean one thing, for one tool.

The tool being dealt with stays on screen after the backend stops listing it (it was just installed), until the owner closes it. The next one appears after that.

## Accessibility and keyboard

A native modal `<dialog>` (`showModal`), so the page behind it is inert. It is labelled by its title (`aria-labelledby`) and described by the "Needed because ..." line (`aria-describedby`). Tab and Shift+Tab wrap inside the dialog. Esc does the same as Cancel, Hide or Close. When the phase changes, focus moves to that phase's main control: Download (or Open download page), the "Who installs it" list, Hide while it runs, Close once it is installed, and Try again after a failure. Status changes are announced through a polite live region. Every control is a native button, select or checkbox.

## Wiring steps

1. **Format.** `types.ts` matches `crates/aai-projectkit/src/install/mod.rs` (checked against its WIRING.md and `docs/development/INTEGRATION_PLAN.md` section 7.7). The one proposed addition is `MissingPrereq.command_with_licence` (`InstallRecipe::command(true)`); until the backend sends it, the popup appends the licence flags itself.
2. **Add Tauri commands** in `apps/desktop/src-tauri/src/commands/prereqs.rs`. Register them in `lib.rs`, list them in `commands.list`, and allow them in `capabilities/default.json`, the same way as the other commands:
   - `prereqs_list_missing {} -> MissingPrereq[]`: `check_prerequisites` for each repository selected for agents, then `install::missing_prereqs(&report, &dismissals, now)` and `install::merge_missing`. Keep a `prereq_id -> CompanyId` map (the company owning the repository) for the next two commands; the UI never sends a company.
   - `prereqs_request_install { prereq_id, assignee, accept_licence } -> InstallRequest`: `InstallService::request_install(prereq_id, company, assignee, accept_licence, &HumanActor, now)`, with the projectkit `HumanActor` built from the session. It records the request and hands it to the boss or the employee; it installs nothing itself.
   - `prereqs_install_status { request_id } -> InstallStatus`: `InstallService::status` (`installed` only after the tool has been run and its version read).
   - `prereqs_dismiss { prereq_id, until } -> ()`: `DismissalBook::dismiss` (one book on `AppCore`, in memory; at most 30 days).
   - `prereqs_list_assignees { prereq_id } -> AssigneeOption[]`: `InstallService::list_assignees(company)`.
   - `prereqs_open_download_page { prereq_id } -> ()`: opens `recipe_for(prereq_id).fallback_url` with the shell opener. It takes an id, not a URL, so the webview cannot ask it to open any other address.
   - Later: `prereqs_cancel_install { request_id }` (`InstallService::cancel`; shows as `failed`, "cancelled by ...").
3. **Write the adapter** in a new `lib/api-prereqs.ts`, using typed `call<T>(command, args)` wrappers like the other `api-*.ts` files. Export a `prereqApi: PrereqApi` object, created once at module level so its identity stays stable (the popup reloads when `api` changes).
4. **Mount it once** in the app shell (`app/AppShell.tsx`), next to the toasts, outside the routed content:
   ```tsx
   <PrereqPopup api={prereqApi} refreshKey={prereqEvents} onError={(e) => console.warn("prereq popup", e)} />
   ```
   Mount it only when there is a backend (`hasBackend()`), and not on the lock screen.
5. **Status: poll or subscribe.** It works without events: it polls `installStatus` every 2 s while an install runs, and re-reads the missing list every 5 minutes (`listRefreshMs`). If the backend emits events (for example `prereq.install_status` and `prereq.missing_changed`), add them to the `AppEvent` union in `lib/events.ts`. Bump a counter on each one and pass it as `refreshKey`: that re-reads the list and polls the status at once. You can then raise `pollMs` to cut the traffic.
6. **Afterwards**, invalidate anything that shows the project's toolchain checks once a status comes back `installed`, so a check that failed for a missing tool can be run again.
