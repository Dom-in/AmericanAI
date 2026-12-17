# Contributing

## Build and test

```
cargo test --workspace          # all backend tests, no network or API keys needed
cargo clippy --workspace -- -D warnings
cargo fmt --all
cd apps/desktop && pnpm install && pnpm tauri dev
```

## Rules

- **A task is complete only when its acceptance criteria are met and tests
  pass.** Update [TASKLIST.md](TASKLIST.md) in the same change.
- No fake data, simulated successes or placeholder features presented as
  working. Unbuilt areas say so.
- No hardcoded model lists, prices or rankings. Models are discovered.
- Errors are returned or logged, never swallowed.
- Domain crates do not depend on each other. Cross-domain needs go through a
  trait implemented in `aai-app`.
- Keep files focused. Split by responsibility before a file becomes a monolith.
- Every dependency needs a reason. Record significant ones in
  `docs/research/TECHNOLOGY_DECISIONS.md`.
- Schema changes are new migration files. Never edit an applied migration.
- SQL built at runtime must come only from constants and be wrapped in
  `sqlx::AssertSqlSafe`. Values are always bound parameters.
