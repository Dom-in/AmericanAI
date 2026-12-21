# aai-extagent: external agent runtime

Runs a vendor's own official coding-agent CLI as the worker for one AI
employee, inside that employee's git worktree. It is for agents that are only
legitimately usable through the vendor's CLI, often with the owner's own
subscription (see `docs/integrations/MUST_SUPPORT.md`).

## The trust boundary

**A vendor CLI's internal tools run outside AmericanAI's per-tool
gatekeeper.** When Claude Code, Gemini CLI or Antigravity edits a file or
runs a shell command, AmericanAI does not see that call before it happens and
cannot hold it for approval. The only boundaries are:

1. **The worktree.** The CLI's working directory is the employee's validated
   worktree (inside the company's worktree folder, never the folder itself).
   This is *not* a file-system sandbox: the CLI runs with the owner's account
   and can read and write anything the owner can.
2. **Approval to launch.** The first use of each exact spec (bound to a
   SHA-256 digest of the spec) in a company needs the owner's approval; any
   change to the spec needs a new one. Under the `AlwaysAsk` policy every
   launch needs its own one-time approval. The emergency stop, a company or
   employee pause and a missing `external_agent.run` permission refuse the
   launch.
   An employee without the permission to change files (`fs.write`) is held
   before anything starts (`RunOutcome::FilesNotAllowed`).
3. **The CLI's own permission controls.** Each known vendor CLI has an
   argument **allowlist** (`argcheck.rs`); anything else is refused. No
   auto-approve or permission-widening flag can be passed (`--yolo`, `-y`,
   `--dangerously-skip-permissions`, `--permission-mode acceptEdits` or
   `bypassPermissions`, `--allowedTools Bash`, `--mcp-config`, ...).
   Recommended per vendor (from MUST_SUPPORT.md):
   What each may do with files (`files.rs`, shown on "AI apps on this PC"):
   - Claude Code: limited by this app. Every launch adds `--restricted
     --strict-mcp-config --tools Read,Edit,Write,Glob,Grep --allowedTools
     "Edit(./**)"` and a settings file that blocks reads and writes outside the
     work folder, switches hooks off and denies agent configuration and `.git`.
     Tool rules in a saved spec are ignored. A version older than 2.1.314, or
     one that does not say its version, does not start (`RunOutcome::TooOld`).
   - GitHub Copilot CLI: `--allow-tool=write` is added; its own path check stays on.
   - Mistral Vibe: `--approval-policy accept-edits`, its own rules.
   - Antigravity: edits in the workspace run by themselves, its own rules.
   - Gemini CLI: refuses edits when nobody can confirm them. `auto_edit` is not
     passed, because no limit to the folder is documented.
   - Muse Code and programs the owner adds: not known.
4. **The Job Object.** On Windows the whole process tree is in a kill-on-close
   job: cancel, timeout, a usage limit and the emergency stop kill it all.
   (Elsewhere the process group is killed.)
5. **Review of the diff.** After the run, `git status`/`git diff HEAD` of the
   worktree is the change set. It goes through the normal review gate; the
   CLI's own account of what it did is informational only.

All CLI output is untrusted: it is parsed into neutral events, never
executed, and reaches a model only inside the standard untrusted-content
fence (`fence_for_model`).

## Repository configuration

Claude Code without `--bare`, and likely every other CLI, loads hooks, MCP
servers and permission rules from the repository (`.claude/`, `.mcp.json`,
`.gemini/`, `.codex/`, `.muse/`, `.vibe/`, `.agents/`). So such a CLI:

- launches only in repositories the owner marked trusted
  (`LaunchGate::repo_trusted`);
- in a folder AmericanAI made itself (`LaunchContext::own_folder`) there is no
  such mark: a CLI that loads configuration from its folder does not start while
  any agent configuration or instruction file is in it or around it, whoever
  wrote it (`RunOutcome::AgentFiles`);
- needs the branch's base (`RunRequest::base_ref`), and is refused when the
  branch since that base, or the uncommitted working tree, changes any of
  those paths. An agent writing `permissions.allow` into `.claude/` in one run
  cannot widen its own permissions in the next.

Post-run git is hermetic (no system/global config, no fsmonitor, external
diff, textconv or attributes file) and refuses to run when the repository's
config defines filters, textconv/diff commands, includes or fsmonitor.

## Sign-in

- **Vendor login** (subscription): the CLI holds the login. AmericanAI starts
  the CLI's own login command (only for a verified human, never during an
  emergency stop, in a job object) and asks the CLI's own status command
  whether it is signed in. `signin` does this with one button and no window
  where the CLI opens the browser itself; `terminal` opens a visible window,
  also for a vendor page that shows a code to paste back. It never reads, copies or moves
  the CLI's token or cookie files, and never offers its own vendor login.
  The child keeps `USERPROFILE`/`APPDATA`/`LOCALAPPDATA` so the CLI finds its
  own login; all vendor key variables (`ANTHROPIC_API_KEY`, `GEMINI_API_KEY`,
  ...) are stripped so a stray key cannot silently replace the subscription.
- **API key**: the key comes from the OS credential store and is set only in
  that child's environment under the vendor's documented variable. **The
  CLI's own shell tools inherit it**, so the AI driving the CLI could read it.
  No supported vendor mechanism keeps it out of the child's shells yet
  (Claude Code's `apiKeyHelper` is the candidate; see WIRING.md), so API-key
  mode is an explicit owner opt-in (`api_key_exposure_acknowledged`, with
  `API_KEY_EXPOSURE_WARNING` on the approval card). After the run the key is
  redacted from the output and diff, changed files are scanned for it, and a
  leak is reported with "rotate the key".
- Each spec declares which modes the vendor's terms allow:
  `Allowed`, `NotAllowed { reason }`, or `Unclear { reason }` ("Unclear (ask
  vendor)"). Only `Allowed` can be used.

## Limits and honesty

- One concurrent run per login by default; more needs
  `concurrency_warning_acknowledged`.
- A usage limit, billing error or lost login reported by the CLI stops the run
  at once and is returned as a `Handover` with the reset time ("Claude
  subscription limit reached until ..."). AmericanAI never retries to get
  around a limit and never switches accounts.
- One launch is one whole task. A CLI is never used as a per-turn model
  endpoint for AmericanAI's own loop.

## Agent Client Protocol

`OutputFormat::AgentClientProtocol` (with `PromptDelivery::Protocol`) runs an
agent that speaks the open Agent Client Protocol v1: JSON-RPC, one message per
line, over the program's own stdin and stdout (`src/acp/`). Everything above
still holds: the same worktree, launch approval, process tree, output limits,
fence and diff review. What the protocol adds is that the agent can *ask*
before it does something:

- A request goes to `RunRequest::permissions`, and from there to the app's
  normal approvals. Nothing is ever accepted automatically. Without somebody
  to ask, the answer is no.
- Only a one-time yes (`allow_once`) is ever given. A request that offers only
  "always" is declined, and so is one whose details are missing, too large to
  show whole, unclear about its choices, or changed while the question was
  open.
- **Asking is up to the agent.** It carries out its own work, so a program
  that does not ask is not held back. This is a courtesy of the agent, not a
  boundary; the boundaries are the ones listed above.
- AmericanAI offers the agent no file or terminal service and no MCP servers.
- The time limit stands still while a question waits for a person (up to 12
  hours for one question, 24 hours in total for a run).

No program is listed as supported: no vendor's terms have been checked for
this way of running, and it has only been tested against the fake agent in
`fake_cli/acp.rs`.

## Presets

`presets::all()`: Claude Code (subscription; `claude -p --output-format
stream-json --verbose --permission-mode dontAsk`), Claude Code (API key,
`--bare`), Gemini CLI (API key only: Google sign-in ended), Antigravity
(`agy -p`, Google account), Freebuff (visible terminal only: no headless mode),
Mistral Vibe and Muse Code (API key; subscription "Unclear (ask vendor)"),
GitHub Copilot CLI (your Copilot account, Free included; account access, not
API: `copilot -s --no-color --no-ask-user --no-auto-update` with the task piped
on stdin, never `-p "<prompt>"`, never `--allow-all*`, `--yolo`,
`--assisted-approval` or `--trust-folder`; sign-in via `copilot login`).
Prompt delivery on stdin is unconfirmed for Gemini, Antigravity, Muse and
Copilot (a file on stdin counting as "piped");
check `--help` of the installed version before approving.
