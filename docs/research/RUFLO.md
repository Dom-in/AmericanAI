# Ruflo (github.com/ruvnet/ruflo): research and what to adopt

Checked 2026-12-19. Scope: the repository README and the READMEs of eight of
its plugins (aidefence, metaharness, protector, loop-workers, intelligence,
rvf, workflows, goals). Nothing was installed or run.

## How to read this report

- **[P]** = from a primary source (the repository) on the date above.
- **[I]** = my inference.
- Ruflo's README makes many performance and adoption claims (routing
  accuracy, download counts, speed-ups). None were checked, and none are
  repeated here as facts.
- No code, assets or wording were copied. Everything below is paraphrase and
  ideas, as with the other reports in this folder.

## 1. What it is

| Aspect | Finding |
|---|---|
| Positioning | An "agent meta-harness" around Claude Code and Codex: agents, hooks, memory and an MCP server added to a project with one `init` command. [P] README |
| Form | TypeScript CLI and MCP server, plus a Claude Code plugin marketplace (48 plugins). Some Rust crates. MIT. [P] README, repo root |
| Surfaces | The coding agent itself (Claude Code, Codex, any MCP client); a "Mission Control" console inside Claude Code; an optional phone connector; a hosted desktop product (ruOS) sold separately. [P] README |
| Users | Developers already using a coding agent who want swarms, memory and guard-rails on top. [I] |

The main difference from AmericanAI: ruflo **extends someone else's agent**,
while AmericanAI **is the agent host** (a desktop app that employs models).
So ruflo's distribution ideas (plugins, `init`) mostly do not transfer, but its
guard-rails and operations ideas do.

## 2. Features that matter to us

| Feature | What it does | Source |
|---|---|---|
| Watchdog for unattended agents ("protector") | 13 narrow rules over categorical events, e.g. a secret sent to a network sink, remote code piped into a shell, a credential read then egress, a risky action **after outside content was read**, a write outside the project, a dependency installed from a URL, peer messages with override phrasing. Modes: off, learn (count only), notify, enforce. Only destructive rules block by default. A learned per-project baseline (tool names, command heads, host classes) alerts only when another signal agrees. Stores tokens such as `git commit` or `github.com`, never argument values or file contents. | [P] plugins/ruflo-protector |
| Console permission levels | Claude's access to the console is `read`, `write`, `manage` or `full`, with `ask` or `auto` approval. **Network, spending and destructive actions need confirmation even in `auto`.** "Take back control" revokes access at once. | [P] README, Mission Control |
| Setup readiness score | Grades an agent setup (fit, coverage, safety, memory, cost) and statically scans MCP tool configurations for security problems without calling them. | [P] plugins/ruflo-metaharness |
| Optional-component contract | The optional integration must be removable: optional dependency only; on failure it reports `degraded` with a reason and exits cleanly; a CI job runs with the component removed. | [P] plugins/ruflo-metaharness (its ADR-150) |
| Background maintenance workers | Built-in recurring jobs: find test gaps, audit, document, refactor, benchmark, consolidate memory. Native scheduling preferred over a polling daemon. | [P] plugins/ruflo-loop-workers |
| Run inspection | Search logs and results, triage failures, **replay a run and compare outcomes**. | [P] README, Mission Control |
| Prompt-injection and PII scanning | Scans content for injection, jailbreaks and PII (emails, keys, ID numbers), with a confidence per threat. | [P] plugins/ruflo-aidefence |
| Portable memory | Export and import an agent's memory between projects, encrypted at rest. | [P] plugins/ruflo-rvf |
| Federation | Agents on different machines or organisations exchange work over mTLS and signed messages; outbound messages pass a PII filter; peers earn trust from history. | [P] README |
| Phone connector | Pairs a phone over LAN or Tailscale with end-to-end encryption; **read-only unless full access is chosen**; a pairing code is treated as a password; devices can be listed and revoked. | [P] README |
| MCP server | Any MCP client can use ruflo's tools (`ruflo mcp start`). | [P] README |

## 3. Where AmericanAI already matches or leads

| Area | AmericanAI | Ruflo |
|---|---|---|
| Budgets | Caps per company and employee that **block** unattended work (`aai-budget`; wired to runs in 0.1.1) | Cost tracking and alerts [P] |
| Model failover | Router with fallback chains and switch-back, handover reports | 5 providers with failover [P]; we have 45 |
| Undo | Snapshots before employee file writes (`aai-undo`) | Not found in the parts read |
| Untrusted content | Untrusted fences for MCP results, planner and summaries; tool gate with grants | aidefence scanning [P] |
| Paired devices | Bridge pairing by one-time code; owner link allows only notifications and allow-once/deny | Phone connector [P] |
| Memory | Six levels, FTS5 plus embeddings (`aai-memory`) | HNSW vector memory [P] |
| Organisation model | Companies, departments, employees, managers, reviews | Swarms with topologies [P] |

## 4. Ideas to adopt (prioritised)

| # | Idea | Why it helps our users | Where in our code | Effort |
|---|---|---|---|---|
| RF-01 | **Sequence rules for unattended runs**: flag or hold a risky tool call that follows outside content (web page, MCP result, email) in the same run; a credential read followed by a network call; a dependency installed from a URL; a write outside the workspace. Notify by default, hold only destructive ones. | Our tool gate judges each call alone. Most real prompt-injection damage is a *sequence*: read something hostile, then act. | `aai-tools` (tool gate), `aai-security` (grants), run transcript in `aai-runtime` | M |
| RF-02 | **Spending, network and destructive actions always ask**, even under "Full access" autonomy, unless a standing approval names that exact action. | Matches the owner's expectation that "full access" never means "spend money unseen". | Autonomy presets in `aai-org` / grants in `aai-security` | S (check first; may already hold) |
| RF-03 | **MCP configuration scan in Check my setup**: static findings for each MCP server the owner added (command runs a shell, unpinned `npx` package, secrets in arguments, remote URL over http). | The owner adds MCP servers by hand; a bad one runs with the employee's rights. | `aai-checkup`, `aai-mcp` | S |
| RF-04 | **Maintenance automation templates**: "find untested code", "dependency audit", "docs out of date", each producing a task with evidence, never a direct change. | Gives a new company useful recurring work on day one. | `aai-automation` templates, `aai-jobs` | S |
| RF-05 | **Compare two runs** of the same task (model, steps, cost, result, review outcome) from the run reports. | Helps the owner pick models and spot regressions after a model change. | `aai-runreport`, desktop Reports | M |
| RF-06 | **Optional-integration contract**: each optional integration (Discord presence, vendor CLI agents, Telegram) reports "unavailable: reason" instead of failing, plus one CI job that builds and tests with them turned off. | Keeps the core app working when an optional piece breaks. | `aai-presence`, `aai-extagent`, `aai-ownerlink`, CI | S |
| RF-07 | **AmericanAI as an MCP server** (local only, off by default): create a task for a company, read its status, list waiting approvals. Approvals stay in the desktop app. | Lets the owner hand work to an AmericanAI company from Claude Code or Codex. | new crate over `aai-tasks` and `aai-org`; reuse `aai-mcp` types | L |
| RF-08 | **Export an employee's memory** in the company bundle (opt-in, reviewed before import, never secrets). | Moving a trained employee to another company or machine. | `aai-bundle`, `aai-memory` | M |

Recommended for 0.1.1: RF-02 (check), RF-03 and RF-06. RF-01 is the most
valuable but needs a design note first. The rest are later.

## 5. Deliberately do NOT copy

- **Unverified claims in the UI or docs** (accuracy percentages, speed-ups,
  download counts). Our rule is that numbers shown come from our own records.
- **Cross-organisation federation.** Bridge is for the owner's own devices.
  Exchanging work with strangers' agents is a large trust problem for little
  owner value today.
- **Swarm consensus protocols** (Raft, Byzantine, gossip) for agent decisions.
  Our hierarchy plus evidence-gated review is simpler and auditable.
- **A plugin marketplace that installs code** before we have signing, scanning
  and review for it (Phase 14 stays templates and skills first).
- **Domain plugins** (trading, music, IoT): outside our product.

## Sources

- https://github.com/ruvnet/ruflo (README, read 2026-12-19)
- https://github.com/ruvnet/ruflo/tree/main/plugins/ruflo-protector
- https://github.com/ruvnet/ruflo/tree/main/plugins/ruflo-metaharness
- https://github.com/ruvnet/ruflo/tree/main/plugins/ruflo-loop-workers
- https://github.com/ruvnet/ruflo/tree/main/plugins/ruflo-aidefence
- https://github.com/ruvnet/ruflo/tree/main/plugins/ruflo-rvf
- https://github.com/ruvnet/ruflo/tree/main/plugins/ruflo-intelligence
- https://github.com/ruvnet/ruflo/tree/main/plugins/ruflo-workflows
- https://github.com/ruvnet/ruflo/tree/main/plugins/ruflo-goals
