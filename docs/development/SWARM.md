# Working as a swarm

Most of this codebase is being written by several AI coding agents working at
the same time, coordinated by a lead agent. This document records the working
rules that make that possible, as they can be observed in the repository, and
the problems the approach has caused.

**Status: descriptive, reconstructed from evidence.** The rules are not
written down elsewhere in the repository. They are inferred from the task
briefs agents receive, the per-agent build directories under `target/`, the
migration numbering, the placeholder `lib.rs` files, the commit history and
[tools/progress-monitor/status.json](../../tools/progress-monitor/status.json).
Where a rule is inferred and not stated, this says so.

## The rules

### One agent, one crate

Each agent owns one crate (or one application folder) and edits nothing
outside it. Shared files are off limits to everyone but the lead: the
workspace `Cargo.toml`, `aai-core`, root-level documents, other crates.

Evidence: the lead registers crates in the workspace ahead of the work, with
a one-line `lib.rs` reading `//! Stub: implemented by the swarm.` (commit
`91db760`, "Register skills, browser, analytics, backup and security
crates"). The owning agent then fills the crate in.

Consequence: an agent that needs a change in a shared type (a new
`EventKind`, a field on a core struct) cannot make it. It works around the
gap inside its own crate and reports the need. Several inconsistencies in
[../architecture/EVENTS.md](../architecture/EVENTS.md) are the result of
that: for example `aai-comms` has its own `CommsEvent` channel because
`EventKind` had no message kinds, and crates reuse `settings_changed` or
`company_updated` for things that have no kind of their own.

### One reserved migration number per crate

Each crate is given a migration number in advance. Numbers are therefore
delivered out of order, and gaps remain while a crate is unfinished. See
[../architecture/STORAGE.md](../architecture/STORAGE.md) for the list and for
why development databases must be treated as disposable.

The reservation table is not stored in the repository (inferred from the
numbering). It should be.

### Private target directories

Agents build with `--target-dir target/agent-<name>` so they do not wait on
each other's Cargo build lock. On 2026-12-17 the directory held
`agent-bridge`, `agent-comms`, `agent-desktop`, `agent-git`, `agent-memory`,
`agent-org`, `agent-router`, `agent-tasks`, `agent-tools`, `agent-wintest`
beside the shared `debug`.

Cost: each private directory was between 0.5 and 2.1 GB, and the shared one
7 GB. With a dozen agents that is over 20 GB of build output. **The system
drive filled up on 2026-12-17** while agents were building: compiles failed
with "os error 112" and linker errors `LNK1140`/`LNK1108`, and file writes
failed with `ENOSPC`. The progress file notes that build output was then
moved to another drive.

Guidance:

- Check free space before starting a build.
- Delete your private target directory when your work is done.
- Do not build crates you do not own unless you must. Use `-p <crate>`.
- Never run `cargo clean` on a directory you did not create.

### The lead integrates

Agents do not commit. The lead reviews each agent's report, runs the tests,
makes the cross-crate changes that no single agent may make, and commits one
subsystem per commit with a message describing what now works. The history
shows this pattern: one commit per crate or per integration step, the
integration commits ("Dispatcher: connect tasks to agent runs...",
"Workforce: organisation adapter, tool registry adapter...") written in
`aai-workforce`.

Consequences to be aware of:

- **The working tree is far ahead of `HEAD`.** At `738a415`, nine crates'
  sources and five migrations were untracked, with only their `Cargo.toml`
  registered, so `HEAD` is not expected to build from a clean checkout.
  Earlier the same day the whole desktop application was untracked. A machine
  failure would lose uncommitted work.
- **The working tree is not always buildable.** Crates are workspace members
  while half-written. `cargo test --workspace` can fail because of another
  agent's unfinished file.
- **Files change under you.** While this documentation was being written,
  three commits landed, several crates replaced their placeholder `lib.rs`, and
  new test files appeared. Re-read what you depend on before you finish.

### Reports, not self-certification

An agent's report states what was built, what was tested and how, and what
was not done. The lead verifies before recording a task as complete in
`TASKLIST.md`. The project rule ("do not claim something works unless you
have actually tested it") applies to agents' reports as much as to
user-facing text.

### Status for the owner

`tools/progress-monitor/status.json` is maintained by the lead: a headline of
what works now, the list of agents and what each is doing, and what is done
and remaining. `ProgressMonitor.ps1` shows it in an always-on-top window.

## Interface contracts between agents

Because agents cannot see each other's work in progress, agreement on shared
vocabulary has to be given to them up front. Where it was not, the crates
diverged. Known cases:

| Topic | What happened |
|-------|---------------|
| Tool identifiers | `aai-org` and `aai-tools` each invented a vocabulary; a translation table was added afterwards in `aai-workforce` and ten ids still map to nothing |
| Model policy | `aai_org::ModelPolicy` and `aai_workforce::AgentModelPolicy` describe overlapping things with no shared fields |
| Event payloads | Publishers and the notification mapper were written independently and disagree on field shapes |
| Status vocabularies | Employee, run and task statuses are three unsynchronised enums |
| Type names | `ModelRef`, `ProviderKind`, `ToolOutput` and `Summariser` each exist twice |

Practice that would have prevented these: before parallel work starts, the
lead writes the shared identifiers, payload shapes and trait signatures into
a file the agents are told to follow, and adds one test per boundary that
feeds real output of one crate into the other.

## Checklist for an agent

1. Read the brief; note what you own and what you must not touch.
2. Read the code you depend on now, not as described in the brief.
3. Use your private target directory; check disk space.
4. Keep to your reserved migration number. Never edit an applied migration.
5. Do not edit shared files. Write down what you need changed.
6. Before finishing, re-read the files you depend on and re-run your tests.
7. Report what you tested, what you only read, and what you could not
   determine. List every mismatch with another crate that you noticed.
