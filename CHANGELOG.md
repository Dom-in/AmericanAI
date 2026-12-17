# Changelog

## Unreleased

### Added
- Cargo workspace and core primitives: typed UUIDv7 ids, error type, event bus,
  risk levels and approval policy.
- SQLite storage with embedded migrations, durable event log and settings.
- Universal Model Gateway: provider-neutral chat API with streaming and tool
  calls; adapters for the OpenAI Chat Completions protocol (17 provider kinds),
  Anthropic Messages, Ollama and a deterministic mock; multiple accounts per
  provider with keys in Windows Credential Manager; live model registry with
  user overrides; usage and cost recording; classified failures with account
  health and cooldowns.
- `AppCore` composition root with a persisted emergency stop.
- Provider contract tests against local HTTP servers.
