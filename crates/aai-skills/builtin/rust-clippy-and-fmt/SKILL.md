---
name: rust-clippy-and-fmt
description: Make Rust code pass `cargo fmt --check` and `cargo clippy -- -D warnings` without changing what it does, and justify every lint you allow. Use when a Rust build or CI job fails on formatting or clippy, before opening a Rust pull request, or when asked to clean up lint warnings in a crate.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
---

# Rust clippy and fmt

The goal is a clean lint run with the program behaving exactly as before.
A lint fix that changes behaviour is a bug fix or a bug, and belongs in a
separate, reviewed change.

## 1. Use the project's own settings

- Look for `rustfmt.toml`, `clippy.toml`, `[lints]` in `Cargo.toml` and the
  workspace, and the lint command in the CI workflow or project scripts.
  Run what CI runs, with the same flags and features.
- Use the toolchain the project pins (`rust-toolchain.toml`). A newer clippy
  has new lints; do not chase lints CI does not see.
- In a large workspace scope the run: `cargo clippy -p <crate> --all-targets -- -D warnings`.

## 2. Formatting first

- Run `cargo fmt` (or `cargo fmt -p <crate>`) and let it rewrite the files.
- Formatting is mechanical. Do not hand-format around it, and do not mix
  formatting of untouched files into a functional change unless asked.

## 3. Clippy, one lint at a time

1. Run clippy and read the first warning in full, including the `help:` and the lint name.
2. Fix it the way the help suggests when that keeps the meaning. Typical safe fixes:
   needless borrows and clones, redundant closures, `len() == 0` to `is_empty()`,
   collapsible `if`, manual loops that are an iterator method.
3. Be careful with fixes that can change behaviour:
   - Integer casts (`as`) to `try_from`: the overflow case now behaves differently. Decide what it should do.
   - `unwrap` and `expect` changes: the error path is new behaviour.
   - Reordering or short-circuiting expressions that have side effects.
   - Changing a public signature (`&String` to `&str`, `Vec<T>` to `&[T]`): callers in other crates may break.
4. Re-run after each group of fixes. Do not let `cargo clippy --fix` rewrite
   the whole crate unattended; review its diff like any other change.

## 4. When to allow a lint

Allow a lint only when the code is right as written and the alternative is
worse. Then:

- Allow it at the narrowest scope: the item or statement, never the crate.
- Prefer `#[expect(clippy::lint_name, reason = "...")]` where the toolchain
  supports it, so the allowance disappears when it is no longer needed;
  otherwise `#[allow(...)]` with a comment.
- The reason says why this case is fine, for example
  `reason = "index is bounded by the check above; iterator form hides that"`.
  "Clippy is wrong" is not a reason.

## 5. Verify

- `cargo fmt --check` passes.
- Clippy passes with the CI flags.
- The crate's tests pass: `cargo test -p <crate>`. Lint fixes that break tests changed behaviour.

## Report

List the lints fixed (name and count), any fix that touched behaviour or a
public signature and why that was safe, every allow or expect with its reason,
and the commands you ran with their results.
