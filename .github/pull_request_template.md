## What changed

<!-- What now works, in one or two sentences. Link the TASKLIST.md item if there is one. -->

## How it was tested

Tick what you ran and paste any failures. Do not tick a step you did not run.

Rust workspace (repository root):

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `cargo test --workspace --locked`
- [ ] `python tools/check-deps.py` (crate dependency classes)

Tauri shell (`apps/desktop/src-tauri`), if touched:

- [ ] `cargo fmt --check`
- [ ] `cargo clippy --all-targets --locked -- -D warnings`
- [ ] `cargo test --locked`

Desktop UI (`apps/desktop`), if touched:

- [ ] `pnpm exec tsc --noEmit` (`pnpm typecheck`)
- [ ] `pnpm exec vitest run` (`pnpm test`)
- [ ] `pnpm run lint:tokens`

Or all at once: `powershell -ExecutionPolicy Bypass -File scripts\check.ps1`.

New or changed tests (file names):

## Security checklist

- [ ] No secrets, API keys, tokens, cookies or personal data in code, tests, logs or screenshots.
- [ ] Untrusted input (model output, tool/MCP results, web pages, files, repository content) is fenced or validated, never executed or trusted as instructions.
- [ ] Actions that need the owner's approval still wait for it; no approval is bypassed or defaulted to "yes".
- [ ] SQL built at runtime comes only from constants; values are bound parameters.
- [ ] Any new dependency has a reason (see CONTRIBUTING.md).

## Screenshots (UI changes)

<!-- Before and after, light and dark if relevant. Remove this section if there is no UI change. -->
