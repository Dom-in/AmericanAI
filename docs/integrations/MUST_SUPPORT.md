# The seven products the owner requires

The owner says AmericanAI must support **Claude, Gemini, Freebuff, DeepSeek,
Mistral, Muse Spark and Antigravity**. They also want to **sign in with the
subscription they already pay for**, on the vendor's own website, because they
have no API key. API keys must still work for anyone who has one.

This page says, for each product, what it is, which official routes a
third-party Windows app may use, what is free, and what AmericanAI may and may
not build. The last part is a plan for an **external agent runtime**: AmericanAI
launches the vendor's own CLI for an employee and never touches the vendor's
credentials.

Research date: 2026-12-18. Every fact links to its official source, and every
source was **checked 2026-12-18**. Anything not confirmed by an official page is
marked "unconfirmed". The pages for Anthropic, Gemini, DeepSeek and Mistral in
[providers/](providers/) cover the APIs in depth; this page does not repeat
them.

Rules from the owner's brief, applied throughout:

- A consumer subscription is not API access unless the vendor says so in writing.
- AmericanAI never extracts session cookies or tokens, never impersonates an
  official client, and never bypasses subscription or usage limits.
- Account-based access (signing in through the vendor's own app or CLI) is kept
  separate from API access (an API key used by AmericanAI's gateway).
- A paid service is never called free.
- Provider terms are followed even when doing so is less convenient.

## Summary

"Subscription sign-in" means: can the owner use a paid (or free) consumer plan,
signed in on the vendor's own site, through AmericanAI?

| Product | What it is | API? | Official CLI/SDK usable by another app? | Free? | Subscription sign-in | Recommended integration | Blockers |
|---|---|---|---|---|---|---|---|
| **Claude** | Anthropic's models; Claude Code is Anthropic's coding agent CLI | Yes: Messages API, key from Claude Console (native adapter exists) | Yes. Claude Code `claude -p` (Agent SDK CLI form), JSON/stream-JSON output. Running it inside another product is allowed if the binary is unmodified and each user signs in with their own credentials | API: no free tier ($5 minimum credit). Claude Free plan exists but is a consumer plan | **Allowed via official CLI** (conditions below). AmericanAI must not offer Claude.ai login itself | 1) API key in the gateway (exists). 2) External runtime: launch the owner's own unmodified `claude` signed in with their Pro/Max/Ultra plan | Owner must install Claude Code and sign in once in a terminal. Plan limits "assume ordinary, individual usage". Repo hooks run in `-p` unless `--bare`, and `--bare` cannot use a subscription |
| **Gemini** | Google's models. Gemini API (AI Studio keys); Gemini CLI (open source) | Yes: OpenAI-compatible endpoint (already in app) | Gemini CLI `-p` with JSON output, but only with a **paid** Gemini API key, Vertex, or an organisation's Code Assist licence | Gemini API has a free tier for some models; free-tier content is used to improve Google products | **Not allowed / no longer available** for Gemini CLI: "Login with Google" for free, AI Pro and AI Ultra ended 2026-06-18. Use Antigravity for the subscription | 1) Gemini API key in the gateway (exists). 2) Subscription users go through Antigravity | Free API tier has low limits and data use. Gemini CLI is now for paid keys and organisations only |
| **Antigravity** | Google's agent-first development platform: desktop app, IDE, `agy` CLI, Python SDK | No API of its own. Gemini models are reached through the Gemini API | Yes. Terms explicitly allow the unmodified CLI in headless mode (`agy -p`) and wrapping it over ACP (`agy acp`) | Free personal plan with a weekly quota, "subject to modification"; interactions may be used to improve Google products (opt-out in settings) | **Allowed via official CLI**. Not allowed as a "raw model proxy for an external agent loop" | External runtime: `agy -p --output-format stream-json`, or `agy acp` | Owner installs `agy` and signs in once interactively. AmericanAI must hand over whole tasks, not single model calls |
| **Freebuff** | Free, ad-funded coding agent from the Codebuff team (codebuff.com now redirects to freebuff.com) | No public API for the free models | The CLI is interactive only (no documented headless mode). `@codebuff/sdk` exists but needs a Codebuff API key (paid credits, current status unconfirmed) | Free models, paid for by ads and data use (training data may be sold). Can be changed or ended "at any time without notice" | **Not allowed** for AI employees: terms require a human to start each session and "remain actively present", and forbid free inference except "through normal use of an official Company product" | Only an "Open in Freebuff" button that opens the owner's own interactive terminal in a worktree. No automation | Terms forbid unattended use; no headless mode; heavy data use |
| **DeepSeek** | DeepSeek's models (V4.1 Flash, V4 Pro) | Yes: OpenAI and Anthropic formats (already in app) | No DeepSeek-made CLI. DeepSeek documents running Claude Code against its Anthropic endpoint with a DeepSeek key. "DeepSeek Harness" is a developer preview | No free tier listed | **Not allowed / none**: the chat-app login is not an API key | 1) API key in the gateway (exists). 2) Optional: the Claude Code runtime pointed at DeepSeek with the owner's DeepSeek key | Prepaid balance needed. Fix gateway bug GW-26 (base URL) |
| **Mistral** | Mistral's models; **Mistral Vibe** (formerly Le Chat) app and Vibe CLI coding agent | Yes: `api.mistral.ai/v1` (already in app) | Vibe CLI `vibe -p` with JSON output (Apache-2.0); Mistral steers automation to API keys | Free mode: Vibe only, **no API** (402). **Pro/Team plans include a monthly API allowance** for "your own applications and third-party tools" | **Allowed through an API key from the plan**: Mistral documents that Pro/Team include API usage. Driving the Vibe CLI with a browser sign-in: **Unclear (ask vendor)** | 1) API key in the gateway (exists); with Pro/Team this uses the plan's API allowance. 2) Later: Vibe CLI runtime with an API key | Free mode cannot use the API. Vibe on Windows is "not primary" |
| **Muse Spark** | Meta Superintelligence Labs' reasoning model (Muse Spark 1.1-1.3), on the Meta Model API; Muse Code is Meta's coding agent CLI | Yes: `https://api.meta.ai/v1`, OpenAI and Anthropic compatible (new provider for the app) | Muse Code `muse exec --json`; docs say "for scripts and CI, use an API key". TypeScript SDK `@muse-code/sdk` | No free tier or credits on official pages. API: $1.25 in / $4.25 out per M tokens. Muse Code subscriptions default to Contributor mode (content used for training) | **Unclear (ask vendor)**: the subscription credential "is for use with Muse Code only" and "works only through the Muse Code CLI while signed in" | 1) New gateway provider "Meta Model API" with an API key. 2) Later: Muse Code runtime with an API key; with a subscription only after Meta confirms | Country availability; no free tier; subscription terms for third-party launching are unstated |

## Claude (Anthropic)

### What it is

Anthropic's Claude models, reached through the Claude API, and **Claude Code**,
Anthropic's coding agent. The Agent SDK is "Claude Code as a library"; it "runs
the Claude Code binary", and other languages can run the CLI as a subprocess
with `-p` and `--output-format json`
([Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview), checked 2026-12-18).

### Official routes

**(a) API.** Native adapter exists (`crates/aai-gateway/src/providers/anthropic.rs`).
Details, pricing and bugs GW-22 and GW-23 are in [providers/anthropic.md](providers/anthropic.md).
"The Claude API has no free tier or self-serve trial"; minimum credit $5. **Claude
Max, Ultra and Team plans include monthly API credits that are claimed in the
Console** ([pricing](https://platform.claude.com/docs/en/about-claude/pricing), checked 2026-12-18).
That is the subscription-funded way to get a real API key.

**(b) Claude Code CLI as an external runtime.** From
[Run Claude Code programmatically](https://code.claude.com/docs/en/headless.md) (checked 2026-12-18):

- `claude -p "<task>"`, with `--output-format json` or `stream-json`
  (`--verbose --include-partial-messages` for streaming). Check `is_error`
  before using `result`. `system/api_retry` events carry an `error` category
  (`rate_limit`, `billing_error`, `authentication_failed`, ...) and, for usage
  limits, `resets_at`.
- Permissions: `--allowedTools` (rule syntax such as `Bash(git commit *)`),
  `--permission-mode` (`dontAsk`, `acceptEdits`, `auto`),
  `--permission-prompt-tool` (an MCP tool that answers approval requests), and
  `--permission-prompts none` for unattended runs. With v2.1.302+, `-p` starts
  in Manual mode, where calls that need approval are denied unless something
  approves them.
- Sessions: `--resume <session_id>`, `--continue`.
- `--max-budget-usd` caps spend; JSON output includes `total_cost_usd`
  (a client-side estimate).
- **Warning from the docs:** without `--bare`, `claude -p` "runs the hooks in a
  project's `.claude/settings.json` and connects the MCP servers in its
  `.mcp.json`, even in a folder you've never trusted". With `--bare`, Claude
  Code "doesn't use your claude.ai login ... or the `CLAUDE_CODE_OAUTH_TOKEN`
  variable": bare mode needs an API key.
- `/login` is not available in `-p` mode.

**Authentication** ([Authentication](https://code.claude.com/docs/en/authentication.md), checked 2026-12-18):

- Sign-in: run `claude` (or `claude auth login`); a browser opens on
  claude.ai. Pro, Max, Ultra, Team and Enterprise accounts can sign in.
- On Windows the login is stored in `%USERPROFILE%\.claude\.credentials.json`.
  **AmericanAI must never read, copy or move this file.**
- Precedence: cloud provider variables, `ANTHROPIC_AUTH_TOKEN`,
  `ANTHROPIC_API_KEY` ("In non-interactive mode (`-p`), the key is always used
  when present"), `apiKeyHelper`, `CLAUDE_CODE_OAUTH_TOKEN`, profiles, then
  the subscription login from `/login`. So a stray `ANTHROPIC_API_KEY` in the
  environment silently replaces the subscription.
- `claude auth status --text` shows when a claude.ai login ends.
- `CLAUDE_CONFIG_DIR` keeps separate accounts apart.

### Subscription sign-in: what the terms say

From [Legal and compliance](https://code.claude.com/docs/en/legal-and-compliance) (checked 2026-12-18):

> "**OAuth authentication** is intended exclusively for purchasers of Claude
> Free, Pro, Max, Ultra, Team, and Enterprise subscription plans and is designed
> to support ordinary use of Claude Code and other native Anthropic applications."

> "Anthropic does not permit third-party developers to offer Claude.ai login
> into their own applications, or to route requests through Free, Pro, Max, or
> Ultra plan credentials on behalf of their users. Moreover, developers may not
> collect, store, or intermediate Claude.ai credentials or session tokens —
> sign-in to a Claude account must complete through Anthropic's own flow."

> "... Nor does it prevent an end user from signing in to the unmodified Claude
> Code binary with their own Claude subscription, including where a platform
> hosts Claude Code as described under *Can customers offer Claude Code in
> their products?* above."

Conditions for running Claude Code in a product (same page): "The Claude Code
binary must not be modified", the product may not "remove, disable, or
restrict any authentication method built into it", and "Customers may not pay
for, resell, or intermediate Claude usage on their end users' behalf. Each end
user must authenticate with their own Anthropic API key, Claude subscription
plan credentials, or 3P inference provider credential". Also: "Advertised
usage limits for Pro, Max, and Ultra plans assume ordinary, individual usage of
Claude Code and the Agent SDK." Naming: AmericanAI may say in plain text that
it "runs Claude Code", but may not use Claude Code or Anthropic names or logos
in its own product or feature names.

The Agent SDK page adds: "Unless previously approved, Anthropic does not allow
third party developers to offer claude.ai login or rate limits for their
products, including agents built on the Claude Agent SDK. Use the API key
authentication methods ..." ([Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview), checked 2026-12-18).

The Consumer Terms forbid accessing the services "through automated or
non-human means, whether through a bot, script, or otherwise", "Except when you
are accessing our Services via an Anthropic API Key or where we otherwise
explicitly permit it" ([Consumer Terms](https://www.anthropic.com/legal/consumer-terms), effective 2025-10-08, checked 2026-12-18).
Anthropic documents and supports `claude -p` with a subscription login (the
headless page and the `claude auth status` warnings for `claude -p` runs), which
reads as explicit permission for the owner's own scripted use of Claude Code.

**Reading for AmericanAI (one owner, own machine, own work):** the owner
installs the unmodified Claude Code, signs in themselves through Anthropic's
flow in a normal terminal, and AmericanAI launches that `claude` binary for the
owner's own tasks. That is the case the legal page carves out. It does **not**
cover AmericanAI showing a "Sign in with Claude" button, embedding the login
page, handling the callback, storing a `claude setup-token` token, or using the
Agent SDK library with a subscription. Running several AI employees around the
clock may go beyond "ordinary, individual usage"; this is a judgement call, so
AmericanAI should cap concurrent Claude Code runs (default 1) and say so. Ask
Anthropic sales if the owner wants more.

### Free usage

None for the API. The Claude Free plan is a consumer plan; whether it includes
Claude Code use is not stated on the pages checked (unconfirmed).

### Owner does / AmericanAI never does

- **Owner:** either create an API key in Claude Console (or claim the plan's
  monthly API credits on Max/Ultra/Team) and paste it into AmericanAI; or install
  Claude Code from Anthropic and run `claude` once in their own terminal to
  sign in.
- **AmericanAI never:** offers Claude.ai login in its own UI; reads or copies
  `.credentials.json`, `CLAUDE_CODE_OAUTH_TOKEN` or keychain entries; asks the
  owner to paste a `setup-token` token; modifies or wraps the binary; calls the
  subscription as a plain model endpoint for its own agent loop; brands
  anything "Claude Code".

## Gemini (Google)

### What it is

Google's Gemini models via the **Gemini API** (keys from Google AI Studio), and
**Gemini CLI**, Google's open-source (Apache-2.0) terminal agent
([README](https://github.com/google-gemini/gemini-cli), checked 2026-12-18).

### Official routes

**(a) API.** Already in the app through the OpenAI-compatible endpoint; see
[providers/gemini.md](providers/gemini.md) (free tier, data use, GW-24/GW-25).
The free tier gives "Free input & output tokens" on some models; content on the
free tier is "used to improve our products"; availability "subject to change"
([pricing](https://aistudio.google.com/docs/pricing), checked 2026-12-18).

**(b) Gemini CLI.** Headless `-p` with `--output-format json` or `stream-json`
([README](https://github.com/google-gemini/gemini-cli), checked 2026-12-18). Consumer
access ended:

- "Starting June 18, 2026, Gemini Code Assist IDE extensions stopped serving
  requests for the Gemini Code Assist for individuals, Google AI Pro, and Google
  AI Ultra tiers. This also applies to usage of Gemini CLI." and "you can no
  longer use the Login with Google option to access the IDE extensions or
  Gemini CLI"
  ([deprecation notice](https://developers.google.com/gemini-code-assist/docs/deprecations/code-assist-individuals), checked 2026-12-18).
- Gemini CLI "will remain accessible via paid Gemini and Gemini Enterprise
  Agent Platform API keys"; organisations on Code Assist Standard/Enterprise
  keep access ([Google blog, 2026-05-19](https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli/), checked 2026-12-18).
  Whether a **free** API key still works with Gemini CLI is not stated
  (unconfirmed); the README says "No free tier or Google AI plans".

### Subscription sign-in

**Not available for Gemini CLI.** A Google AI Pro/Ultra subscription is used
through **Antigravity** (next section). The Gemini API never accepts a consumer
subscription; it needs an AI Studio key.

### Owner does / AmericanAI never does

- **Owner:** create a key in Google AI Studio and paste it into AmericanAI.
  Free-tier keys work for some models with low limits and data use.
- **AmericanAI never:** uses Google account cookies or OAuth tokens for the
  Gemini API; tells the owner the free tier is permanent; launches Gemini CLI
  for a consumer account (it no longer works).
- Gemini CLI as a runtime is low priority: it only adds value for owners with
  a paid key, who can already use the gateway directly.

## Antigravity (Google)

### What it is

Google's "agentic development platform". The candidates for the name were the
Google product and nothing else of note; it is Google's. Four surfaces share
one harness: **Antigravity 2.0** (desktop app for parallel agents),
**Antigravity CLI** (`agy`, "designed for command-line workflows and headless
execution"), **Antigravity IDE**, and the **Antigravity SDK** (Python)
([Google Cloud blog, 2026-06-10](https://cloud.google.com/blog/topics/developers-practitioners/choosing-your-surface-antigravity-20-antigravity-cli-antigravity-ide-or-antigravity-sdk), checked 2026-12-18).
The CLI replaced Gemini CLI for consumer accounts.

### Official routes

**(a) API.** None of its own. For "your own agent loop", Google points to a
Gemini API key ([FAQ](https://antigravity.google/docs/faq/), checked 2026-12-18).

**(b) CLI and ACP.** From [Headless mode](https://antigravity.google/docs/cli/headless/) (checked 2026-12-18):

- `agy -p "<task>"`; `--output-format text|json|stream-json` (stream starts with
  `init`, ends with `result`); `--json-schema`; `--model`, `--effort`;
  `--continue`, `--conversation`; `--print-timeout`; `--sandbox`.
- Approvals: actions needing approval that cannot be obtained are soft-denied
  and the run still exits 0. `--dangerously-skip-permissions` approves
  everything; scoped `permissions.allow` rules in `settings.json` are the
  recommended alternative.
- "Headless mode uses your cached credentials"; sign in once in an interactive
  `agy` session first. An unauthenticated run exits with
  `authentication required`.
- Windows: PowerShell 5.1 and cmd strip quotes from inline JSON, so pass the
  schema as a file.

`agy acp` runs Antigravity as an Agent Client Protocol server over JSON-RPC on
stdin/stdout and "reuses the cached credentials"; `agy acp --login` signs in a
personal account ([ACP](https://antigravity.google/docs/cli/acp/), checked 2026-12-18).
Whether `agy` forwards permission requests to the ACP client is not stated on
that page (unconfirmed; the ACP protocol itself has a permission request).

Install on Windows: download `https://antigravity.google/cli/install.ps1` and run
it with `--skip-path`. Sign-in options: personal Google account (Free, Pro or
Ultra), Workspace/Cloud SSO, ADC, or a Gemini API key (`modelProvider: gemini`
plus `GEMINI_API_KEY`). The CLI keeps its sign-in in **Windows Credential
Manager**; `agy logout` clears it ([Authenticate](https://antigravity.google/docs/install/), checked 2026-12-18).
The SDK authenticates with a Gemini API key, Gemini Enterprise, ADC or local
models; Google-account sign-in is not mentioned for the SDK
([SDK authentication](https://antigravity.google/docs/sdk/authentication/), checked 2026-12-18).

### Subscription sign-in: what the terms say

From [Antigravity terms](https://antigravity.google/terms/) and the
[FAQ](https://antigravity.google/docs/faq/) (checked 2026-12-18; the terms page
shows no last-updated date):

- Permitted: "running the unmodified Antigravity harness through its supported
  interfaces", including "calling it as a tool or subagent from another
  harness", "wrapping it with a third-party user interface (e.g., via agent
  client protocol)" and "using the Antigravity CLI in headless mode".
- Prohibited: "using entitlements or credentials (such as OAuth tokens)
  provided by the Antigravity service" "outside the official Antigravity
  runtime"; "modifying or bypassing the Antigravity runtime"; "repurposing the
  Antigravity harness to act as a raw model proxy for an external agent loop";
  "sharing, pooling, or reselling individual entitlements across multiple users".
- "Violations may result in suspension of your Antigravity access".

**Reading for AmericanAI:** launching the owner's signed-in, unmodified `agy`
in headless or ACP mode is explicitly allowed. AmericanAI must give `agy` a
whole task and let Antigravity run its own loop; it must not send AmericanAI's
own turn-by-turn prompts through `agy` as if it were a model API.

### Free usage

Free and Google AI Plus get "A meaningful quota, refreshed weekly"; Pro and
Ultra get more, refreshed every five hours. "Usage limits for this service are
subject to modification." AI credits beyond quota are for Pro/Ultra only and
are paid ([Plans](https://antigravity.google/docs/plans/), checked 2026-12-18).
Interactions on the consumer version may be used "to evaluate, develop, and
improve Google and Alphabet research" and reviewed by people; opt-out in
settings ([terms](https://antigravity.google/terms/), checked 2026-12-18).

### Owner does / AmericanAI never does

- **Owner:** install `agy` from Google, run `agy` once and sign in with their
  Google account; optionally set the data-use preference.
- **AmericanAI never:** reads Credential Manager entries written by `agy`;
  passes `--dangerously-skip-permissions`; uses `agy` as a model endpoint for
  its own loop; turns on AI-credit overages for the owner.

## Freebuff

### What it is

Candidates: Freebuff by the Codebuff team (Y Combinator), or nothing else
found. It is the Codebuff team's product: "The largest free AI coding agent",
"Built by the team behind Codebuff", funded "by ads inside the app"
([README](https://github.com/CodebuffAI/freebuff), Apache-2.0, checked 2026-12-18).
`codebuff.com` now redirects (308) to `freebuff.com` (checked 2026-12-18).
Freebuff also covers chat, a website builder and an assistant ("Buffy")
([freebuff.com](https://freebuff.com), checked 2026-12-18).

### Official routes

**(a) API.** None for the free models. The terms say "You may not call the
underlying servers or endpoints directly or through scripts"
([terms](https://freebuff.com/terms-of-service), checked 2026-12-18).

**(b) CLI/SDK.** `npm install -g freebuff`; commands `freebuff login`,
`freebuff doctor`, `--continue`, `--cwd path`, and in-session slash commands.
**No headless, print or JSON mode is documented**
([Terminal docs](https://freebuff.com/docs/cli), checked 2026-12-18).
`@codebuff/sdk` (Apache-2.0, v0.10.7, last published 2026-09-29) runs Codebuff
agents from code with a `CODEBUFF_API_KEY` from codebuff.com
([npm registry](https://registry.npmjs.org/@codebuff/sdk), checked 2026-12-18).
Since codebuff.com now redirects to Freebuff, whether those keys and paid
credits still exist is **unconfirmed**. The terms say SDKs are "governed by"
their own published terms.

### Subscription sign-in: what the terms say

From the [terms of service](https://freebuff.com/terms-of-service) (last
updated 2026-11-25, effective 2026-12-26; checked 2026-12-18; the version in
force before 2026-12-26 was not seen):

> "A human must initiate each session and remain actively present while it runs."

Prohibited: "Access free AI model inference except through normal use of an
official Company product that offers it"; "Resell, rent, proxy, relay, or
otherwise provide access to Service"; circumventing "payment or eligibility
requirements". Free access is for "individual, human-directed use".

**Reading for AmericanAI:** an AI employee working unattended through Freebuff
breaks "remain actively present", and there is no headless mode to launch
anyway. **Not allowed.** The one compliant feature is an **"Open in Freebuff"**
button that opens a normal, visible terminal in the employee's worktree running
`freebuff`, which the owner then drives themselves. AmericanAI does not type
into it, read its output or count it as an employee's work.

### Free usage

"Freebuff costs nothing. Ads pay for it": a banner labelled "Ad" plus
"occasional sponsored cards". Paid plans (Starter $8, Plus $25, Pro $60 per
month) give "a bigger daily pool"; the free pool size is not stated
([How it is free](https://freebuff.com/docs/free), checked 2026-12-18). The
service may be changed or discontinued "at any time without notice" (terms).
Data: prompts and project data may personalise ads; "Some models and features
collect Prompt and Project Data, including agent traces, for AI training";
"We may sell data submitted through models or features that collect data for
AI training"; no training opt-out is described
([privacy policy](https://freebuff.com/privacy-policy), checked 2026-12-18).
The owner should not point Freebuff at code they cannot share.

### Owner does / AmericanAI never does

- **Owner:** install Freebuff and use it by hand if they want it.
- **AmericanAI never:** runs Freebuff unattended, scripts its terminal, calls
  its endpoints, blocks or hides its ads, or routes the owner's Claude or
  ChatGPT subscription through Freebuff's "bring your own" feature on the
  owner's behalf.

## DeepSeek

### What it is and what changed

DeepSeek's API. Confirmed today: OpenAI format at `https://api.deepseek.com`,
Anthropic format at `https://api.deepseek.com/anthropic`; current models
`deepseek-flash` (now V4.1-Flash-1214) and `deepseek-v4-pro`; old names
`deepseek-v4-flash*` are retired and redirected; no free tier mentioned
([API docs](https://api-docs.deepseek.com/), checked 2026-12-18). Everything else
is in [providers/deepseek.md](providers/deepseek.md). Gateway bug GW-26 (the
catalogue's `/v1` base) still applies.

### Agent products

- No DeepSeek-made CLI. DeepSeek lists agent integrations (Claude Code, Codex,
  OpenCode, OpenClaw, Hermes and others). For Claude Code it documents
  `ANTHROPIC_BASE_URL=https://api.deepseek.com/anthropic`,
  `ANTHROPIC_AUTH_TOKEN=<DeepSeek key>` and model mappings
  ([Claude Code guide](https://api-docs.deepseek.com/quick_start/agent_integrations/claude_code/), checked 2026-12-18).
  AmericanAI's Claude Code runtime could therefore run on a DeepSeek key, with
  the key injected into the child process by AmericanAI from its own secret
  store (it is AmericanAI's key to handle, unlike a vendor login).
- **DeepSeek Harness**: a workspace agent with web UI and Python SDK, labelled
  "Preview" ([quickstart](https://deepseek-harness.github.io/deepseek-harness/en/guide/quickstart), checked 2026-12-18).
  Install, licence, headless mode and Windows support are unconfirmed. Not
  worth supporting yet.

### Subscription sign-in

**None.** The DeepSeek chat app login is not an API key. Owner creates a key on
the DeepSeek Platform and tops up a balance.

## Mistral

### What it is and what changed

Mistral's API, plus **Mistral Vibe** (the app, "formerly Le Chat") and the
**Vibe CLI**, a "Terminal-native coding agent powered by Devstral"
([pricing](https://mistral.ai/pricing/), checked 2026-12-18). API details are in
[providers/mistral.md](providers/mistral.md). **One change to that page:** paid
plans now include API usage.

- "Pro and Team plans include both Vibe usage and API usage, as two separate
  monthly allowances." "Free mode includes only Vibe usage." Usage from
  non-Mistral tools "counts toward the API monthly usage"
  ([Subscriptions](https://docs.mistral.ai/admin/billing-usage/subscriptions), checked 2026-12-18).
- "The API allowance covers API usage, such as calls from your own applications
  and third-party tools"
  ([API keys and profiles](https://docs.mistral.ai/vibe/code/cli/api-keys-profiles), checked 2026-12-18).
- Free mode API keys still fail with 402 code 2314
  ([Usage limits](https://docs.mistral.ai/admin/billing-usage/usage-limits), checked 2026-12-18).
- Pro $14.99/month, Team $24.99/user/month, excluding tax; "Subject to fair
  usage limits and Mistral's Terms of Service" ([pricing](https://mistral.ai/pricing/), checked 2026-12-18).

A Mistral subscription is the one case where a consumer plan comes **with
written API access**: the owner on Pro or Team creates an API key and uses it
in AmericanAI's existing Mistral provider. Which key type draws on the plan's
API allowance (a Studio key versus the "plan key" from Code > Vibe Code CLI) is
not stated on the pages fetched; a search summary of Mistral's docs says to use
a pay-as-you-go console key for automation, not the Vibe plan key (unconfirmed;
check before writing the UI text).

### Vibe CLI

Apache-2.0 ([repo](https://github.com/mistralai/mistral-vibe), checked 2026-12-18).
Programmatic mode: `vibe -p` / `--prompt-file`; `--output text|json|streaming`;
`--approval-policy ask|accept-edits|smart-approve|auto-approve` (default
`accept-edits`); "Without `--auto-approve`, a tool call that would ask for
approval is denied"; `--enabled-tools`/`--disabled-tools`; `--max-turns`,
`--max-price`, `--time-limit`; `--resume`
([programmatic mode](https://github.com/mistralai/mistral-vibe/blob/main/docs/programmatic-mode.md), checked 2026-12-18).
Signs in "with your Mistral account in the browser by default"; an API key is
for "automation"; keys are kept in the OS keyring or `~/.vibe/.env`
([API keys and profiles](https://docs.mistral.ai/vibe/code/cli/api-keys-profiles), checked 2026-12-18).
"Vibe runs on Windows, but macOS and Linux are the primary supported platforms"
([quickstart](https://docs.mistral.ai/mistral-vibe/introduction/quickstart), checked 2026-12-18).

### Subscription sign-in

- **Through an API key:** allowed and documented (Pro/Team API allowance).
- **Driving the Vibe CLI signed in with a browser session from AmericanAI:
  Unclear (ask vendor).** Mistral's docs direct automation to API keys, and no
  page found says whether a third-party app may launch the browser-signed-in
  CLI. Until Mistral confirms, the Vibe runtime runs only with an API key, which
  AmericanAI passes as `MISTRAL_API_KEY` to the child process.

## Muse Spark (Meta)

### What it is

Candidates: Meta's **Muse Spark** model, or Meta's older "Spark" naming in
press; the official name is Muse Spark. It is "a reasoning model from Meta
Superintelligence Labs", in "public preview" on the **Meta Model API** (blog
dated 2026-07-08) ([Build with Muse Spark](https://dev.meta.ai/resources/blog/build-with-muse-spark/), checked 2026-12-18).
Current ids: `muse-spark-1.3`, `muse-spark-1.2`, `muse-spark-1.1`
([Meta Model API](https://dev.meta.ai/products/meta-model-api/), checked 2026-12-18).
Meta also has **Muse Code**, "Meta's coding agent for the terminal and CI"
([Muse Code docs](https://dev.meta.ai/docs/muse-code), checked 2026-12-18).

### Official routes

**(a) API.** Base `https://api.meta.ai/v1`, `Authorization: Bearer`; "drop-in
compatible with the OpenAI SDK, the Anthropic SDK, and OpenAI-compatible agent
CLIs" (Chat Completions, Responses, Messages) ([docs](https://dev.meta.ai/docs), checked 2026-12-18).
Price for Muse Spark 1.1-1.3: $1.25 input, $0.15 cached input, $4.25 output per
million tokens; limits per team (for example `muse-spark-1.3`: 3,000 RPM,
4,000,000 TPM); Model API runs in Standard mode, where "your content is not
used to train Meta models"
([pricing and rate limits](https://dev.meta.ai/docs/pricing-rate-limits), checked 2026-12-18).
No free tier or free credits on official pages (a press report of $20 starting
credits is unconfirmed). Availability: "most countries and territories where
Meta AI is available and billing is supported", with a list of restricted
countries ([supported countries](https://dev.meta.ai/help/accounts-and-login/supported-countries),
[geographic use policy](https://dev.meta.ai/legal/geographic-use-policy), checked
2026-12-18 via search summary; full country list unconfirmed).

**(b) Muse Code CLI and SDK.** Windows install `irm https://dev.meta.ai/install.ps1 | iex`;
`muse exec "<prompt>"` for scripts and CI; TypeScript SDK `@muse-code/sdk`
over a session protocol (`muse serve`) ([Muse Code docs](https://dev.meta.ai/docs/muse-code), checked 2026-12-18).
`muse exec --json` prints JSONL events; exit codes 0/1/2/130/143;
`--disable-approval` (sandbox stays on) and `--yolo` (no approvals, no sandbox);
`--max-model-steps`, `--session-id` ([Extending](https://dev.meta.ai/docs/muse-code/extending), checked 2026-12-18).
Auth: browser sign-in or an API key; "For scripts and CI, use an API key";
precedence `META_API_KEY`, stored key, stored browser session
([Muse Code auth](https://dev.meta.ai/docs/muse-code/auth), checked 2026-12-18).

### Subscription sign-in

Muse Code subscriptions ("Everyday", "High", "Power", "Maximum" usage, with
five-hour and weekly allowances) default to **Contributor mode**, where Meta
may "use your content to train future Meta models"; `muse exec` accepts
`--contributor-mode on|off`. The subscription credential "is for use with Muse
Code only" and "works only through the Muse Code CLI while signed in"
([Subscriptions](https://dev.meta.ai/docs/muse-code/subscriptions), checked 2026-12-18).
Plan prices are not on that page (press reports of $5-$50/month are unconfirmed).

**Unclear (ask vendor).** Using the subscription through the Muse Code CLI
itself is what Meta describes, and headless `muse exec` honours the saved
setting, but no page says whether another app may launch the signed-in CLI.
Until Meta confirms, AmericanAI supports Muse Spark with an API key only.

## What AmericanAI may build, per vendor

| Vendor | Build now | Build later / conditional | Never |
|---|---|---|---|
| Claude | Keep the API-key provider; fix GW-22/GW-23. External runtime "Claude Code (your subscription)" that launches the owner's own unmodified `claude`, signed in by the owner in their own terminal | Same runtime in API-key mode (`--bare`, key injected by AmericanAI) and DeepSeek mode | Claude.ai login button or webview; reading `.credentials.json`; storing `setup-token` tokens; Agent SDK with subscription; using `claude -p` as a model endpoint for AmericanAI's own loop |
| Gemini | Keep the API-key provider; fix GW-24/GW-25; show the free-tier data notice | Gemini CLI runtime for paid keys (low priority) | Google login for Gemini CLI; Google cookies or tokens |
| Antigravity | External runtime "Antigravity (your Google account)" via `agy -p --output-format stream-json`, then via `agy acp` | Antigravity with the owner's Gemini API key (`modelProvider: gemini`) | Reading Credential Manager entries; `--dangerously-skip-permissions`; per-turn model proxying |
| Freebuff | "Open in Freebuff" button: a visible terminal in the worktree for the owner | Revisit if Freebuff publishes a headless mode and terms that allow unattended use | Any unattended or scripted Freebuff use; calling its endpoints; ad blocking |
| DeepSeek | Keep the API-key provider; live-check GW-26 | DeepSeek key as a backend for the Claude Code runtime | Chat-app login |
| Mistral | Keep the API-key provider; UI text: "Pro and Team include API usage; Free mode does not" | Vibe CLI runtime with an API key | Driving a browser-signed-in Vibe until Mistral confirms; reading `~/.vibe/.env` or the keyring |
| Muse Spark | New gateway provider "Meta Model API" (OpenAI-compatible base `https://api.meta.ai/v1`, models list, error map) | Muse Code runtime with an API key; subscription mode only after Meta confirms | Using the "Muse Code only" credential outside Muse Code; turning Contributor mode on for the owner |

What the owner can do today without an API key: Claude (sign in to Claude
Code), Antigravity (sign in to `agy`, which also covers their Gemini
subscription), and Freebuff (by hand). With no subscription and no key:
Gemini's free API tier (a key from AI Studio is free to create).

## External agent runtime: design

### Idea

Today an employee's run is driven by AmericanAI's own loop in `aai-runtime`,
which calls a model through `ModelClient` and tools through `ToolExecutor`. An
**external agent runtime** is a second kind of worker: AmericanAI gives a whole
task to a vendor's own agent CLI, launched headless in the employee's git
worktree, and records what it did. The vendor's CLI runs its own loop with its
own login. This is the only form Antigravity's terms allow ("not a raw model
proxy"), and it matches Anthropic's carve-out for the unmodified Claude Code
binary.

### Rules

1. **Credentials stay with the CLI.** For subscription mode, AmericanAI stores
   no secret. It never opens, reads, copies, hashes or backs up vendor
   credential files, keyrings or Credential Manager entries (including in
   `aai-backup` and diagnostics bundles). For API-key mode, the key comes from
   AmericanAI's own Windows Credential Manager store and is passed only as an
   environment variable to that one child process.
2. **Sign-in happens outside AmericanAI.** The owner signs in through the
   vendor's own flow in their own terminal. AmericanAI may show the official
   command to run (`claude`, `agy`) and a button that opens a normal terminal
   window with it; it never embeds the login page or handles the callback.
3. **Login state via official commands only.** `claude auth status --text`
   for Claude. For `agy`, `muse` and `vibe` no status command was confirmed
   (unconfirmed): treat an `authentication required` result as "signed out".
4. **Clean environment.** Start the child with an allowlisted environment. In
   subscription mode remove `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`,
   `CLAUDE_CODE_OAUTH_TOKEN`, `GEMINI_API_KEY`, `META_API_KEY`,
   `MISTRAL_API_KEY`, so the CLI's own login is used and nothing of the
   owner's leaks across vendors.
5. **Unmodified binary.** Resolve the vendor's installed executable; never
   patch, wrap or ship it. Record its version (`--version`) with each run.
6. **Whole tasks only.** One launch = one task (objective, acceptance checks,
   worktree). No per-turn prompting through the CLI.
7. **Permissions and approvals still apply.** Map the employee's permissions to
   the CLI's own controls, and default to deny:
   - Claude: `--permission-mode dontAsk` plus `--allowedTools` built from the
     employee's grants; approvals through `--permission-prompt-tool` pointing
     to an MCP tool that AmericanAI serves (via `aai-mcp`) and that asks the
     owner through the existing approval queue. Never `bypassPermissions`.
   - Antigravity: `permissions.allow` rules; never
     `--dangerously-skip-permissions`; under ACP, answer permission requests
     from the approval queue (unconfirmed that `agy` sends them).
   - Vibe: `--approval-policy accept-edits` or `ask` with
     `--enabled-tools`; never `--auto-approve`.
   - Muse Code: default approvals with sandbox; never `--yolo`.
   - Anything the CLI does is also checked afterwards: AmericanAI diffs the
     worktree, runs its own tests, and the change goes through the normal
     review and PR gates. No CLI can push, merge or touch other worktrees
     (`aai-git` keeps credentials for pushing; the child gets none).
8. **Output is untrusted.** Parse JSON lines with size and depth limits; unknown
   event types are kept as opaque text. Text from the CLI is data, never
   instructions to AmericanAI. Results are summarised for the employee's
   transcript with clear provenance ("reported by Claude Code").
9. **Repository-supplied config.** Claude Code in `-p` without `--bare` runs
   the repo's `.claude/settings.json` hooks and `.mcp.json` servers. Only launch
   it in worktrees of repositories the owner marked trusted; show a warning
   when a branch adds or changes `.claude/`, `.mcp.json`, `.muse/hooks.json`,
   `.vibe/` or Antigravity plugin files.
10. **Limits and honesty.** Cap concurrent runs per vendor login (default 1 for
    subscriptions). A usage-limit event becomes a handover: the run pauses,
    writes its handover report, and the router may continue on another worker,
    shown to the owner as "Claude subscription limit reached until <time>".
    Never retry in a loop to get around a limit, and never rotate accounts to
    evade one.
11. **Process control on Windows.** Launch through the existing Job Object
    runner so cancel, timeout and the emergency stop kill the whole tree. For
    Claude, prefer ending a turn cleanly (close stdin / SDK-style interrupt)
    before killing, so the session can resume.

### Shape in the code

**`aai-gateway`** (accounts, catalogue, health):

- New `AuthMethod::VendorCli`: the account holds no secret; credentials live in
  the vendor CLI. Add `ProviderKind::MetaModelApi` for Muse Spark (OpenAI
  compatible) with its own error map.
- A runtime catalogue next to `catalog.rs`: `RuntimeKind { ClaudeCode,
  AntigravityCli, MistralVibe, MuseCode, GeminiCli }` with executable names,
  install page URL, supported auth modes (`Subscription`, `ApiKey`,
  `ApiKeyVia(ProviderKind)` for DeepSeek-through-Claude-Code), status command if
  any, and the terms note shown in the UI.
- Health: "installed" (resolve executable, `--version`), "signed in" (official
  status command where one exists), "limited until" (from the last run's events).
- Secrets: API-key mode reuses `secrets.rs`; nothing new is stored for
  subscription mode.

**`aai-runtime`** (runs, handover, fallback):

- New trait `ExternalAgent`: `start(task, worktree, policy) -> stream of
  AgentEvent`, `interrupt()`, `resume(session_ref)`. One adapter per vendor
  translates its JSON events into neutral `AgentEvent`s (message, tool call,
  tool result, permission request, usage/limit, cost estimate, final result,
  error class).
- A run gets an executor kind: `Internal` (today's engine with `ModelClient`)
  or `External(RuntimeKind, account)`. External runs reuse `RunStore`, progress
  notes, `ToolExecution` records (marked "performed by external agent") and
  `HandoverReport`, so another worker can pick up the task.
- `FailureKind` gains mappings for the CLIs' categories (Claude:
  `rate_limit`, `billing_error`, `authentication_failed`; Antigravity:
  `authentication required`; Muse: exit codes) into Transient, AccountUnavailable
  (with reset time) or Fatal.

**`aai-tools`** (process, workspace, approvals):

- Reuse `process.rs` (Job Object, whole-tree kill, timeout, output caps) with a
  streaming-stdout variant for long runs, and an environment allowlist option.
- `workspace.rs` fixes `cwd` to the employee's worktree; refuse a worktree
  outside the company's repositories.
- `approval.rs` serves permission requests from external agents (through the
  MCP permission tool or ACP) using the same policy and owner queue as built-in
  tools; `audit.rs` records each decision.
- `sys.detect_toolchains` gains entries for `claude`, `agy`, `vibe`, `muse`, so
  the "missing tool" prompt can offer the vendor's official install page. An
  install is done only after the owner confirms, using the vendor's own
  installer, by an employee with the right permission.

Also touched: `aai-mcp` (serving the permission tool to Claude Code),
`aai-app` (wiring and the emergency stop), `aai-backup` (exclude vendor
credential paths), `apps/desktop` (an "Agent runtimes" section on the Agents
tab: Installed / Signed in / Limit status, "Open terminal to sign in", and the
terms note per vendor).

### Steps

1. **Docs and gateway fixes (small).** Update `providers/mistral.md` and the
   README provider text for the Pro/Team API allowance; add "Meta Model API"
   research page and catalogue entry; fix GW-22/23/24/25/26.
2. **Runtime catalogue and detection.** `RuntimeKind`, executable detection,
   version capture, `claude auth status` check, Agents-tab status row. No runs
   yet. Contract tests with fake executables that print recorded JSON.
3. **Claude Code adapter (subscription first).** `claude -p --output-format
   stream-json --verbose`, `--permission-mode dontAsk`, `--allowedTools`,
   `--permission-prompt-tool`, `--resume`. Event parser with fuzz tests on
   malformed input. Handover on usage limit. Concurrency cap 1.
4. **Antigravity adapter.** `agy -p --output-format stream-json`, scoped
   `permissions.allow`, schema passed as a file on Windows. Then an ACP client
   for `agy acp` if permission requests are forwarded.
5. **API-key modes.** Claude Code with `--bare` and an AmericanAI-held key; the
   DeepSeek backend mapping; Vibe with `MISTRAL_API_KEY`; Muse Code with
   `META_API_KEY`.
6. **Freebuff button.** Opens a visible terminal in the worktree; nothing else.
7. **Ask vendors in writing** before any subscription mode for Mistral Vibe
   and Muse Code, and before raising Claude Code concurrency above one.

### Open questions (unconfirmed)

- Whether a free Gemini API key still works in Gemini CLI.
- Whether `agy` forwards ACP permission requests, and whether it has a
  login-status command.
- Which Mistral key type draws on the Pro/Team API allowance.
- Whether Meta allows another app to launch a subscription-signed-in Muse Code.
- Whether Codebuff API keys and `@codebuff/sdk` billing still exist after the
  codebuff.com redirect.
- Whether many concurrent AI employees on one Claude subscription count as
  "ordinary, individual usage".
