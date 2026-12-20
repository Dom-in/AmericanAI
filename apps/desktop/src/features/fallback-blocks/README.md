# Fallback blocks

A visual editor for one employee's fallback chain: which model is tried first,
which problems move the work on to the next block, how long to back off, and
how the chain ends. Blocks snap together top to bottom.

Mounted on the employee page ("Models and fallbacks") with `fallbackChainApi`
from `lib/api-staffing.ts`, and inside the "New company" wizard. It never
calls Tauri itself: everything goes through the `FallbackChainApi` prop, and
nothing is shown until that adapter answers.

## Files

| File | What it holds |
|---|---|
| `types.ts` | Chain JSON types (mirror of `crates/aai-staffing/CHAIN_FORMAT.md`) and the `FallbackChainApi` adapter interface |
| `logic.ts` | Pure logic: labels, validation, move/insert/remove, drag landing index, proposal diff, undo stack, palette grouping |
| `FallbackChainEditor.tsx` | `FallbackChainEditor` (loads through the adapter) and `ChainEditorBody` (the editor once data is in) |
| `ChainBlock.tsx`, `Palette.tsx`, `ProposalPanel.tsx` | Block, palette and "Auto set up" diff views |
| `fallback-blocks.css` | Styles, tokens only; imported by the editor |
| `logic.test.ts`, `FallbackChainEditor.test.ts`, `fixtures.test-data.ts` | Tests and their fixtures (fixtures are never imported by the editor) |

## Blocks and rules

- **Try**: a model on "any account of the provider" or on one account, with 1 to 5 attempts. **Try local** is the same block for a model served on this computer.
- **On failure** conditions snap into a Try block: rate limited, out of credits, usage limit, sign-in problem, provider down, model unavailable, network, server error, any problem. A listed problem moves on to the next block; any other problem goes straight to the end block.
- **Wait**: back-off before the next block (1 s to 60 min).
- **Ask me** / **Stop**: end blocks. Exactly one, always last; adding one replaces the other.
- Every Try block shows its tier (Frontier, Strong, Standard, Light, Unrated) and whether this employee's role may use it. Eligibility comes from the backend (`checkEligibility`), is asked again 250 ms after each change, and an ineligible block turns red with the backend's reason. Save and "Apply to whole company" stay disabled until there are no errors and the eligibility report is for the current chain.

## Keyboard

On a block: Up/Down move focus, Home/End jump, Alt+Up/Alt+Down move the block, Delete or Backspace removes it, A or Insert jumps to the palette search (palette items are added below the focused block). Ctrl+Z undoes, Ctrl+Y or Ctrl+Shift+Z redoes. Every change is announced in a polite live region. With the pointer, drag a block by its grip; Escape or pointer cancel aborts.

## Optional props

- `onChange(chain)`: called with the whole chain after every edit (not for the chain as loaded), before any save. Used by the new company wizard to keep a draft chain without saving.
- `hideApplyToCompany`: hides "Apply to whole company", for chains of an employee whose company does not exist yet.

## Wiring steps

1. **Check the format.** When `crates/aai-staffing/CHAIN_FORMAT.md` is final, compare it with `types.ts`. Rename fields there if the backend's names differ; keep conversions in the adapter only if a type cannot match. The editor was written before that document existed.
2. **Add Tauri commands** (Rust, in `apps/desktop/src-tauri/src/commands/`, registered in `lib.rs`, listed in `commands.list` and allowed in `capabilities/default.json` as the other commands are):
   - `staffing_get_chain { employee_id } -> ChainContext` (`version` is `StoredChain.version`, null when nothing is saved)
   - `staffing_save_chain { employee_id, chain, scope: "employee" | "company", expected_version } -> SaveResult` (`expected_version` is the editor's `expectedVersion` argument; return the new `StoredChain.version` as `version`) (company scope writes the chain to every employee of the employee's company and returns the ones skipped, with a reason, when their role may not use a model in it)
   - `staffing_propose_chain { employee_id } -> ChainProposal` (reason per proposed step id)
   - `staffing_check_eligibility { employee_id, chain } -> EligibilityReport` (verdict and plain-language reason per Try step id, plus the role's minimum tier)
   - Models can reuse the existing model registry command: map `ModelEntry` to `ModelOption` (`tier: tierFromRating(entry.overrides.tier)`, `local: entry.local`, `available: isSelectable(entry)`), so no new command is needed for `listModels`.
   The names above are suggestions; use whatever the staffing crate exposes.
3. **Write the adapter** in a new `lib/api-staffing.ts` (the other `api-*.ts` files show the pattern: typed `call<T>(command, args)` wrappers), exporting a `fallbackChainApi: FallbackChainApi` object. Create it once at module level so its identity is stable (the editor reloads when `api` changes).
4. **Mount it.** Either as a tab of the employee page ("Model policy", see `features/organisation/EmployeePage.tsx`):
   ```tsx
   <FallbackChainEditor api={fallbackChainApi} employeeId={employee.id} onSaved={() => queryClient.invalidateQueries({ queryKey: ["employee", employee.id] })} />
   ```
   or as its own route in `app/routes.tsx`, for example `/employees/:employeeId/fallback`, reading `employeeId` from the route params.
5. **Navigation.** If it gets its own route, add an entry to `app/nav.ts` under the AI Resources hub ("Fallback order"), and a command-palette entry if nav entries are not registered there automatically.
6. **Invalidate queries** after save (step 4) for anything that shows the employee's model policy, and for every employee after a company-wide apply.
