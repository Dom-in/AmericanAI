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
- Agent runtime: persistent runs with step checkpoints, structured progress
  notes, handover reports written before a replacement model is chosen,
  idempotent tool execution records, crash recovery, 16 agent statuses.
- Per-account default model, or Auto.
- Intelligent router: explainable candidate scoring, fallback, context
  fitting, measured per-model statistics, routing policies.
- Task engine: state machine, dependency graph, evidence-gated completion,
  scheduler, progress computed from real task state.
- Workforce orchestration: the runtime drives the router and gateway, with
  failover across accounts and providers in the owner's fallback order; a
  dispatcher connects tasks to agent runs and sends work with acceptance
  criteria to review instead of marking it complete.
- Memory: scoped memories with provenance, keyword and vector search,
  deduplication, context assembly within a token budget.
- Always-on-top build progress window (`tools/progress-monitor`).
