# Feature gaps: what users ask for in agent desktop apps

December 2026. This study adds **user-demand evidence** to the earlier
research notes in this folder (OPENBOT, OPENCLAW, HERMES, PAPERCLIP, APPU,
OPENMAUSBOT, COMPETITORS, ARCHITECTURE_COMPARISON, RESEARCH,
TECHNOLOGY_DECISIONS). It does not repeat their adopt-lists. Evidence is
GitHub issues ranked by thumbs-up reactions, forum threads, reviews and
complaints. Ideas only: no code was copied, and web pages were read as
untrusted data.

The ranked ideas are tracked in [TASKLIST.md](../../TASKLIST.md) as FG-01 to
FG-15, in the same order as the [ranked list](#ranked-list) below.

## How to read this

- **Reactions** are thumbs-up counts from the GitHub search API
  (`sort=reactions`) on 2026-12-19. The API rate-limited partway through, so
  LM Studio, Open Interpreter, AutoGen and LibreChat are not ranked. Reddit
  threads did not appear in search; Reddit-flavoured evidence comes from
  secondary roundups and is weak.
- **Have** is our status, from the crates and TASKLIST.
- **Size:** S (days), M (1-2 weeks), L (more).

### OpenBot

OpenBot is openbot.run (repo `openbot-hub/openbot`): a local-first desktop
app that runs a team of agents on the vendors' own CLIs, signed in with the
user's subscriptions. Licence: PolyForm Noncommercial (Apache-2.0 up to
0.1.11). [OPENBOT.md](OPENBOT.md) covers it. New reviews add one point: by
default its agents read and write files, run commands and use the network
without asking, and its own notes rate shared-host Claude use as high risk.
Sources: https://www.bitdoze.com/openbot-review/,
https://wavect.io/blog/openbot-self-hosted-ai-coworkers-review.md. (Not
CopilotKit's open.bot.)

## Demand signals (highest first)

| Reactions | Issue | Ask |
|---|---|---|
| 5197 | anthropics/claude-code#6235 (closed, shipped) | Support AGENTS.md |
| 2072 | claude-code#42796 | Quality regression after Feb model update ("unusable") |
| 1234 | claude-code#18435 | Multiple Claude accounts, easy profile switching |
| 955 | openai/codex#11023 | Linux desktop app |
| 820 | claude-code#107757 | Privacy problem in the User-Agent header |
| 787 | claude-code#36151 | Multi-account switching on mobile |
| 696 | codex#10450 | Remote development in the desktop app |
| 548 | claude-code#27302 | Several accounts on the same connector |
| 546 | codex#59060 | "Told to reboot a server, it destroyed systemd… cost me $10,000+" |
| 544 | claude-code#31005 | AGENTS.md and `.agents/skills/` |
| 525 | codex#2109 | Event hooks |
| 519 | codex#8745 | LSP integration (auto-detect and auto-install) |
| 513 | codex#9203 | Bring back /undo |
| 465 | claude-code#1455 | Respect the XDG/base data directory |
| 411 | codex#9224 | Codex Remote Control |
| 407 | codex#2101 | Plan Mode |
| 363 | codex#28879 | Rate-limit cost per token jumped 10-20x, 5h budget drained |
| 251 | codex#58530 | December 2026 usage-limit changes |
| 248 | codex#3000 | Voice transcription |
| 247 | codex#2998 | Diff and approval inside the IDE |
| 236 | codex#11626 | /rewind that reverts both the chat and the code edits |
| 213 | codex#13993 | Standalone Windows installer |
| 70 | paperclipai/paperclip#187 | Local LLMs through Ollama (top Paperclip ask) |
| 65 | NousResearch/hermes-agent#38602 | Desktop client-only install (connect to a remote host) |
| 61 | hermes-agent#18080 | Readable dashboard themes |
| 58 | cline/cline#5915 | Weaker models struggle; Cline says to use Claude |
| 55 | hermes-agent#18715 | Remote agent with local tool execution |
| 52 | openclaw/openclaw#5799 | "Stabilisation mode" (reliability before features) |
| 44 | paperclip#2092 / OpenHands#9354 | Copilot CLI adapter / Gitea-Forgejo support |
| 40 | paperclip#49 | Chat with agents |
| 34 | cline#1959 | MCP servers: no way to see logs |
| 26 | anything-llm#3087 | Choose the storage folder at install |
| 25 | aaif-goose/goose#887 | Handle API rate limits sensibly |
| 22+18 | ruvnet/ruflo#670, #710 | A proper uninstall |
| 19 | paperclip#2004 | Talk to the CEO through Telegram or WhatsApp |
| 19 | anything-llm#1505 | Langfuse / LangSmith observability |
| 17 | paperclip#1858 | Company-level knowledge layer (wiki, role context) |
| 17 | anything-llm#4493 | Several connections to the same provider type |
| 16 | CherryHQ/cherry-studio#9186 | Retry automatically on empty or error replies |
| 16 | cherry-studio#14387 | Telemetry that persists after opt-out |
| 4 | openclaw#39685 | Egress firewall (allowed and denied domains) |

### Qualitative sources

- **Manus credit burn.** One loop used 3,200 of 4,000 credits in 12 minutes;
  users cannot see the cost before a run.
  https://preuve.ai/blog/manus-ai-review,
  https://www.trustpilot.com/review/manus.im
- **OpenClaw token cost.** About $18.75 overnight asking "is it daytime
  yet", because the full history is resent each turn.
  https://www.notebookcheck.net/18-75-overnight-to-ask-Is-it-daytime-yet-The-absurd-economics-of-OpenClaw-s-token-use.1219925.0.html
- **OpenClaw security.** Malicious skills (ClawHavoc, 341 skills) and exposed
  gateways. https://www.theregister.com/2026/02/03/openclaw_security_problems/,
  https://www.kaspersky.com/blog/openclaw-vulnerabilities-exposed/55263/
- **Paperclip operators.** Silent long runs looked dead, so a duplicate
  spawned and stole the lock. A head agent re-delegated work forever.
  Instruction files were ignored. Approval gates stall an unattended company.
  Fresh installs default to full-auto.
  https://andrew.ooo/posts/paperclip-review-open-source-ai-agent-company-orchestration/
- **Cursor cloud agents.** One agent ran 6 hours burning tokens after it
  should have stopped. VM resets lost logs. Pricing is unclear.
  https://forum.cursor.com/tag/long-running-agents/374,
  https://dev.to/onepizzateam/cursor-3-shipped-parallel-agents-and-the-community-cant-agree-on-whether-thats-good-1p3n
- **Loop breakers.** Requested in Cursor (staff said it does not exist yet):
  https://forum.cursor.com/t/agent-enters-infinite-loop-re-reading-the-exact-same-file-range-with-auto-mode/170975,
  https://forum.cursor.com/t/detect-composer-agent-tailspin-churn/50396.
  The pattern ships in OpenRouter's Agent SDK
  (https://openrouter.ai/docs/agent-sdk/call-model/doom-loop-detection) and
  Pydantic AI (https://pydantic.dev/docs/ai/harness/detect-loops/).
- **Overnight runaway spend.** $437, $250 and similar; people ask for hard
  stops, not alerts.
  https://dev.to/magicrails/i-let-my-ai-agent-run-overnight-it-cost-437-dd7,
  https://dev.to/devtoolpicks/ai-agents-are-burning-through-bills-overnight-how-to-stop-a-runaway-claude-code-session-201g,
  https://fortune.com/2026/02/23/always-on-ai-agents-openclaw-claude-promise-work-while-sleeping-reality-problems-oversight-guardrails/
- **Review fatigue.** "After the tenth approval you're clicking through."
  Wanted: a review inbox, risk-focused review, batched comments, tracking of
  what has been seen. https://zeli.app/story/49995778.md (Pinrail Show HN),
  https://stevekinney.com/courses/ai-development-setup/reviewing-agent-work/llms.txt,
  https://posthog.com/docs/posthog-desktop/code-review,
  https://producthunt.com/products/seendiff
- **Parallel agents.** Worktrees stop file collisions but not merge
  conflicts; overlapping scope is the main cause, and setup overhead caps
  people at 3-4 parallel tasks.
  https://dev.to/sahil_kat/how-to-keep-parallel-coding-agents-from-stepping-on-each-other-e5g,
  https://dev.to/maverickdotdev/we-ditched-worktrees-for-claude-code-heres-what-we-use-instead-5b22,
  https://www.producthunt.com/posts/emdash
- **Claude Code demand clusters (W14).** MCP reliability first by volume;
  then stopping background agents and completion notices, context and
  resource controls, and token use not matching the limits shown.
  https://study8677.github.io/ReadYourUsers/en/archive/2026-W14/anthropics-claude-code.html
- **Codex app.** Lag, a request to reset context (not only compact), Linux
  and remote workspaces.
  https://community.openai.com/t/codex-desktop-app-your-favourite-missing-features/1384985
  (seen via search summary only),
  https://www.devclass.com/development/2026/02/05/traditional-ides-not-the-right-tool-for-development-with-agentic-ai-openai-claims/4090132
- **Local apps.** LM Studio's MCP setup is "cumbersome" and installed plugins
  cannot be updated
  (https://www.computerwoche.de/article/4131576/lm-studio-angetestet.html).
  Goose desktop is less polished; users want an integrated terminal
  (https://github.com/aaif-goose/goose/discussions/10356).
- **Table stakes (late-2026 changelogs).** Claude Code Desktop: in-app
  browser, background computer use, long-running MCP tasks, /desktop hand-off
  (https://code.claude.com/docs/en/changelog). Codex app: retries for failed
  queued messages (https://developers.openai.com/codex/changelog).

## Ideas in detail

Each idea lists the ask and its evidence, what we already have, what to
build, value, size and risk.

### FG-01. Loop and runaway circuit breaker
- **Ask:** stop repeated identical tool calls and churn automatically, with
  hard stops rather than alerts. Evidence: Cursor threads, Manus and OpenClaw
  cost stories, Paperclip's endless re-delegation. Strong and widespread,
  spread across many places rather than one issue.
- **Have:** partly. `aai-budget` caps (CR-01). The quiet-run indicator
  (CR-13) is display only. `aai-runtime` shaper adds repeat-read notes. No
  fingerprint-based breaker, no re-delegation cap.
- **Build:** in `aai-runtime`, fingerprint each call (tool + normalised
  arguments + result hash) within a run. First trip: add a corrective note.
  Second: park the run as needs-attention for the owner. Cap re-delegations
  per task in `aai-tasks`/`aai-org`.
- **Value:** very high; protects money while the owner sleeps. **Size:** S.
- **Risk:** false positives on polling tools (per-tool exemption). Parking is
  always reversible.

### FG-02. AGENTS.md / CLAUDE.md / `.agents/skills` import
- **Ask:** claude-code#6235 (5197, shipped), #31005 (544), Roo #11368. The
  de-facto standard; users expect every tool to honour it.
- **Have:** no. `aai-projectkit` detects CONTRIBUTING and PR templates only.
  `aai-skills` uses SKILL.md.
- **Build:** `aai-projectkit::rules` reads AGENTS.md (nested, nearest wins),
  CLAUDE.md and GEMINI.md as **data**: summarised into the task brief, never
  treated as owner instructions. `aai-skills` lists the repo's
  `.agents/skills/` as untrusted skills that need review before first use.
- **Value:** high; agents get the repo's rules for free. **Size:** S.
- **Risk:** prompt injection through repo files. Needs the NC-02 "data not
  instructions" rule and the skill scanner.

### FG-03. Hard guard on destructive commands
- **Ask:** codex#59060 (546, $10k+ of damage from "reboot a server").
- **Have:** tool permissions enforced outside the LLM (`aai-security`,
  `aai-tools`), with hard-refused actions in grants.
- **Build:** a deterministic classifier for destructive shell commands
  (recursive deletes, `git reset --hard`, `git clean`, force-push, dropping
  databases or tables, formatting, service managers, disk tools, registry
  hives, container prune). It always asks, even under standing approvals,
  explains the blast radius, and takes an `aai-undo` snapshot first.
- **Value:** high. **Size:** S.
- **Risk:** bypass through obfuscation. Parse with a real command-line parser
  (Roo #12040 asks for the same) and ask when unsure.

### FG-04. Rewind chat and files together
- **Ask:** codex#9203 /undo (513), #11626 /rewind of chat and code (236).
  Hermes has checkpoints.
- **Have:** `aai-undo` file snapshots (CR-08) and run checkpoints in
  `aai-runtime` engine recovery (resume only).
- **Build:** "rewind to step N" restores the `aai-undo` snapshot, cuts the run
  transcript at the same step, and resumes with an optional new instruction.
  Shown on the run timeline.
- **Value:** high. **Size:** M.
- **Risk:** shell side effects outside the workspace cannot be undone; label
  them and never claim a full undo.
- **Status (v0.1.1):** built. `aai-undo` keeps per-step file versions
  (`undo_versions`, migration 0072) and `rewind_files`; `aai-runtime`
  `Engine::rewind` archives the cut-off transcript and tool records in
  `run_rewinds`; `aai-app` `rewind_run` checks for a person, refuses
  conflicts unless overwrite is confirmed, audits (`run.rewind`,
  `files.restore`) and can continue the run with a new instruction. The run
  page has "Rewind to here" on each step and lists archived branches.

### FG-05. Cost preview and live spend meter per task
- **Ask:** Manus users cannot see the cost before running (top complaint);
  opaque Cursor pricing; unpredictable OpenClaw bills; codex#28879 (363).
- **Have:** `aai-budget` caps, `estimate_tokens` in `aai-router`,
  provider-reported pricing only (ADR-09).
- **Build:** before a task starts, an estimated range (model, context size,
  expected steps from similar past runs in `aai-analytics`). While it runs, a
  live "spent / cap" counter on the task card and tray, with CR-01's 80%
  warning.
- **Value:** high trust signal. **Size:** M.
- **Risk:** wrong estimates. Always show a range with its basis; leave
  subscription CLIs' internal pricing out.

### FG-06. Review inbox with risk ranking
- **Ask:** Pinrail, approval-fatigue writing, PostHog batched comments,
  seendiff, codex#2998 (247).
- **Have:** `aai-digest` (CR-11), `aai-runreport` (CR-12), reviewer stages
  (CR-14, planned). No unified diff inbox.
- **Build:** one inbox of every pending PR, diff and approval, ranked by risk
  (files touched, security-sensitive paths, size, missing tests), tracking
  seen parts, sending batched comments back as one follow-up. An approval goes
  stale if the diff changes during review.
- **Value:** high; the owner is the bottleneck. **Size:** M.
- **Risk:** UI work only. Risk scoring stays deterministic, outside the LLM.

### FG-07. Subscription usage meter and wait-for-reset (within terms)
- **Ask:** codex#58530 (251), #28879 (363), #34035 (178); ccusage-style tools
  are popular; Claude Code W14 "usage stats don't match limits".
- **Have:** `aai-extagent` runs vendor CLIs; nothing reads usage.
- **Build:** show only what the vendor CLI reports through documented outputs
  (status or usage commands, rate-limit errors with reset times, local usage
  logs the CLI writes for its user). When an external agent hits its limit,
  park its tasks until the reported reset, or offer the owner's configured
  API-key fallback.
- **Value:** high for a subscription-heavy owner. **Size:** M.
- **Risk (terms):** never call private endpoints, extract tokens or cookies,
  or rotate accounts to get around limits. No documented signal means
  "unknown".
- **Status (v0.1.1):** built from run output only. Claude Code's
  `rate_limit_event` and Codex's `rate_limits` windows are kept per agent
  (`aai-app/src/ext_agents/usage.rs`) and shown on Agent apps and the
  provider dashboard, otherwise "not available". A reported limit parks the
  agent's tasks until the reset. Not built: a usage or status command (no
  documented one reports headroom; `claude auth status` reports sign-in
  only), local usage logs, and the API-key fallback offer.

### FG-08. Probe local models before assigning them
- **Ask:** cline#5915 (58), paperclip#187 (70) and #2979 (18), goose#4197,
  cline#1418 (R1 on Ollama cannot use tools).
- **Have:** Ollama and LM Studio runtimes, `aai-models` tri-state
  capabilities, `aai-staffing` eligibility.
- **Build:** a one-click probe in the Agents tab testing tool calling, JSON
  output, context length and speed. Results fill the tri-state capabilities,
  so staffing never puts a model that cannot call tools into a worker
  position.
- **Value:** high. **Size:** S.
- **Risk:** results depend on quantisation; store per exact model tag.

### FG-09. Model quality canary per position
- **Ask:** claude-code#42796 (2072), openclaw#5799 (52). Paperclip measured a
  26% quality loss from a conflicting system prompt.
- **Have:** `aai-staffing` tiers, `aai-analytics`, fallback chains (CR-03).
- **Build:** a small fixed eval set per position (boss, manager, worker,
  reviewer), run weekly or after a provider model change. Each model is
  scored against its own baseline; a drop suggests moving the position to the
  next model in the chain. The owner approves.
- **Value:** high; directly "right model per position". **Size:** M.
- **Risk:** canary token cost (tiny, opt-in, budgeted); noisy results (repeat
  runs and thresholds).

### FG-10. Overlap detection for parallel tasks
- **Ask:** parallel-agent posts (conflicts come from overlapping scope),
  Emdash.
- **Have:** worktrees in `aai-git`, `aai-reposync`, `aai-extagent`; conflicts
  become tasks (OG-04).
- **Build:** before parallel assignment, `aai-codeindex` predicts the files
  and symbols each task touches and warns about or serialises overlaps.
  During runs, an expiring lease per file or module surfaces collisions
  early. Rebase on `dev` before opening a PR.
- **Value:** high for a large agent pool. **Size:** M.
- **Risk:** wrong predictions only cost parallelism. Leases must expire.

### FG-11. Plan, then approve, then execute
- **Ask:** codex#2101 (407), OpenHands #8964.
- **Have:** `aai-planner`; assistant proposals (CR-10).
- **Build:** above a size or risk threshold, the employee first produces an
  editable plan (steps, files, tools, cost estimate from FG-05). The owner or
  a reviewer approves; execution is checked against the plan's tool and
  folder scope.
- **Value:** medium-high. **Size:** S.
- **Risk:** friction; opt-in per company and threshold-driven.

### FG-12. Phone steering beyond approve and deny
- **Ask:** codex#9224 (411), #10450 (696), hermes#11911, paperclip#2004 (19)
  and #14736.
- **Have:** `aai-ownerlink` (Telegram, OG-07), `aai-bridge`, `aai-notify`.
- **Build:** from the phone: add a task or a note, read a short digest
  status, pause or resume a scope. Every change lands as a proposal the boss
  carries out under the normal rules.
- **Value:** high. **Size:** M.
- **Risk:** attack surface. Keep one-time pairing, rate limits and the person
  check; no tool calls directly from chat.

### FG-13. Per-skill and per-employee network limits, pinned skills
- **Ask:** openclaw#39685, ClawHavoc, the Snyk audit. OG-09: "no per-skill
  network limit is enforced yet".
- **Have:** `aai-security::EgressPolicy`, `aai-skills` scanner and curator.
- **Build:** domain allowlists enforced in the HTTP tool and MCP proxy, per
  skill and per employee. Skills pinned by content hash, diff shown on
  update, re-approval after any change. No install-time scripts (do not
  follow openclaw#80213).
- **Value:** high. **Size:** M.
- **Risk:** process-level egress for external CLIs cannot be enforced without
  WFP or admin rights; say so honestly (RESEARCH lesson 7).

### FG-14. Owner event hooks
- **Ask:** codex#2109 (525), Roo #11504.
- **Have:** `aai-automation` (triggers, health, pre-check).
- **Build:** owner-defined hooks on lifecycle events (task done, PR opened,
  CI failed, budget at 80%) running a script, webhook or skill through the
  same permission engine, each shown with its last result.
- **Value:** medium-high. **Size:** M.
- **Risk:** hooks execute code: approval, a scope and audit entries.

### FG-15. Labelled multiple accounts per vendor
- **Ask:** claude-code#18435 (1234), #36151 (787), #27302 (548),
  anything-llm#4493 (17).
- **Have:** `aai-gateway::profiles`, `aai-extagent` (OG-01, OG-06).
- **Build:** several named connections of one vendor ("Work Claude",
  "Personal Claude"), each signed in by the owner through the vendor's own
  app. Each company or position picks one explicitly.
- **Value:** high signal. **Size:** S-M.
- **Risk (terms):** never switch accounts automatically to get around limits.
  Fallback may move to a different provider or an API key, never to another
  subscription account of the same vendor. Separate config directories only
  through each vendor's documented switches.

### Lower-ranked ideas

| Idea | Evidence | Have | Size | Note |
|---|---|---|---|---|
| MCP server health and log viewer in the Agents tab | Claude Code W14 top cluster; cline#1959 (34) | `aai-mcp` | S | Could merge into OG-01 health |
| Retry on empty or truncated replies, honouring rate-limit headers | cherry#9186 (16), goose#887 (25) | `aai-router` fallback; only `Retry-After` handled (NC-06) | S | Treat an empty reply as a failover reason |
| Liveness for long, silent external runs; never respawn on silence alone | Paperclip duplicate spawn | CR-13, CR-15 | S | Process liveness and output heartbeats |
| Outbound-traffic panel and no-telemetry proof | claude-code#107757 (820), cherry#14387, crewAI#372 | `aai-checkup`, `aai-security` | S-M | Privacy differentiator |
| Choose data folder at install; clean uninstall with optional wipe | claude-code#1455 (465), anything-llm#3087 (26), ruflo#670/#710 | installer (ADR-20) | S | |
| Company knowledge base with provenance | paperclip#1858 (17), anything-llm#3855 | `aai-memory` | M | Append-only (RESEARCH lesson 5) |
| LSP diagnostics after edits | codex#8745 (519) | `aai-codeindex` | L | Install through the OG-05 missing-tool popup |
| Client-only desktop connecting to a host PC | hermes#38602 (65), #18715 (55), codex#10450 (696) | `aai-bridge` | L | Later |
| OpenTelemetry/Langfuse export (opt-in) | anything-llm#1505 (19), Roo #11185 | event log | M | Off by default |
| Gitea, Forgejo, GitLab | OpenHands#9354 (44), paperclip#1052 | `aai-git` (GitHub, Forgejo from v0.1.5) | M | Forgejo done ([FORGEJO.md](../integrations/FORGEJO.md)); Gitea and GitLab open |
| Voice input (local speech-to-text) | codex#3000 (248), cherry#41 | none | M | Nice to have |
| Readable themes and high contrast | hermes#18080 (61), openclaw#28300 | desktop tokens | S | Accessibility |

## Ranked list

| Rank | ID | Idea | Crates | Size |
|---|---|---|---|---|
| 1 | FG-01 | Loop and runaway circuit breaker | `aai-runtime`, `aai-tasks` | S |
| 2 | FG-02 | AGENTS.md / CLAUDE.md / `.agents/skills` import, as data | `aai-projectkit`, `aai-skills` | S |
| 3 | FG-03 | Destructive-command hard guard | `aai-security`, `aai-tools`, `aai-undo` | S |
| 4 | FG-04 | Rewind chat and files to step N | `aai-undo`, `aai-runtime`, desktop | M |
| 5 | FG-05 | Cost preview and live spend meter | `aai-budget`, `aai-router`, `aai-analytics` | M |
| 6 | FG-06 | Review inbox with risk ranking | `aai-digest`, `aai-runreport`, desktop | M |
| 7 | FG-07 | Subscription usage meter and wait-for-reset, documented output only | `aai-extagent` | M |
| 8 | FG-08 | Local-model capability probe | `aai-models`, `aai-staffing` | S |
| 9 | FG-09 | Model quality canary per position | `aai-staffing`, `aai-analytics`, `aai-router` | M |
| 10 | FG-10 | Overlap detection for parallel tasks | `aai-codeindex`, `aai-tasks`, `aai-reposync` | M |
| 11 | FG-11 | Plan, approve, execute for large or risky tasks | `aai-planner`, `aai-assistant` | S |
| 12 | FG-12 | Phone steering: add task, add note, pause, status | `aai-ownerlink`, `aai-notify` | M |
| 13 | FG-13 | Per-skill network allowlists and hash-pinned skills | `aai-security`, `aai-skills` | M |
| 14 | FG-14 | Owner event hooks | `aai-automation` | M |
| 15 | FG-15 | Labelled multiple accounts per vendor, no automatic rotation | `aai-gateway`, `aai-extagent` | S-M |
