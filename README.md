# AmericanAI

An AI operating system for building and running AI companies. You own the
company; AI employees with roles, managers, memory and tools do the work.
Models are interchangeable: when one provider hits a usage limit, work moves
to another without losing progress.

Status: early development. See [TASKLIST.md](TASKLIST.md) for what is
actually finished and [ROADMAP.md](ROADMAP.md) for the plan.

## What works today

- **Model Gateway**: 20 provider kinds (Anthropic, OpenAI, Gemini, xAI,
  DeepSeek, Mistral, OpenRouter, Together, Fireworks, Groq, Perplexity,
  Cohere, Hugging Face, Ollama, LM Studio, llama.cpp, LocalAI, vLLM, custom
  OpenAI-compatible endpoints, and an offline mock). Multiple accounts per
  provider, keys stored in Windows Credential Manager, live model discovery,
  usage and cost recording, health and cooldowns.
- **Agent runtime**: persistent runs with checkpoints, structured handover
  reports, model switching on limits and outages, idempotent tool execution
  and crash recovery.

Everything is testable offline with no API keys.

## Build

Requirements: Rust (MSVC toolchain), Node and pnpm for the desktop app.

```
cargo test --workspace
```

## Documents

- [ARCHITECTURE.md](ARCHITECTURE.md)
- [SECURITY.md](SECURITY.md)
- [CONTRIBUTING.md](CONTRIBUTING.md)
- [docs/architecture/MODEL_GATEWAY.md](docs/architecture/MODEL_GATEWAY.md)
- [docs/research/](docs/research/)

## Progress monitor

`tools/progress-monitor/Start-ProgressMonitor.cmd` opens a small always-on-top
window showing what is being built and what remains.
