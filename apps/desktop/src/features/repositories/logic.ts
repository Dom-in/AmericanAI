/**
 * Pure logic of the Repositories screen: branch-name patterns (a mirror of
 * aai-reposync's `render_pattern` / `validate_pattern`, so the preview matches
 * what agents will really create), CI badges, confirmation rules, settings
 * validation, check-plan editing and labels. No React, no I/O.
 */
import type {
  BranchClass,
  BuildSettings,
  CheckPlan,
  CheckStep,
  CiState,
  CommitConvention,
  OpenAgentBranch,
  Outcome,
  PrCiStatus,
  PrereqKind,
  PrereqReport,
  PrereqStatus,
  ProjectProfile,
  RemoteMode,
  RepoSyncView,
  SettingsPatch,
  SourceRef,
  StaleBranch,
  SyncRun,
  Toolchains,
  WorkBranchPreview,
} from "./types";
import { t, plural, localizeFields } from "@/lib/i18n";

/** Same strings as `Tone` in components/ui.tsx (kept here so this file has no JSX import). */
export type Tone = "neutral" | "ok" | "warn" | "danger" | "accent";

// ---- Limits (mirrors of the crates' constants) ------------------------------------

export const DEFAULT_BRANCH_PATTERN = "ai/{employee}/{task-slug}";
export const PATTERN_VARS = ["employee", "task-slug", "task-id"] as const;
export const MAX_BRANCH_LEN = 100;
export const MAX_PATTERN_LEN = 120;
export const MIN_INTERVAL_SECS = 60;
export const MAX_INTERVAL_SECS = 86_400;
export const DEFAULT_INTERVAL_SECS = 300;
export const PUSH_REMOTE = "origin";
export const PLAN_VERSION = 1;
export const MAX_STEPS = 60;
export const MAX_COMMAND_CHARS = 8000;
export const MAX_PARALLEL_BUILDS = 16;
export const MAX_DISK_GUARD_GB = 4096;
export const MIN_CI_FIX_ATTEMPTS = 1;
export const MAX_CI_FIX_ATTEMPTS = 10;
/** Prerequisites with an install recipe (`install/recipes.rs`); only these can open the install popup. */
export const INSTALLABLE_PREREQS: readonly string[] = ["rust", "dotnet-sdk-8", "node", "pwsh", "git"];

export const INTERVAL_OPTIONS: readonly { value: number; label: string }[] = [
  { value: 60, label: "Every minute" },
  { value: 300, label: "Every 5 minutes" },
  { value: 900, label: "Every 15 minutes" },
  { value: 1800, label: "Every 30 minutes" },
  { value: 3600, label: "Every hour" },
  { value: 21_600, label: "Every 6 hours" },
  { value: 86_400, label: "Once a day" },
];
for (const o of INTERVAL_OPTIONS) localizeFields(o, `repositories.interval.${o.value}`, ["label"]);

// ---- Branch names -----------------------------------------------------------------

/** `aai_git::pr::slugify`: lowercase ASCII letters and digits, single `-` between runs, at most `max` characters. */
export function slugify(s: string, max: number): string {
  let out = "";
  for (const c of s) {
    if (/^[A-Za-z0-9]$/.test(c)) out += c.toLowerCase();
    else if (!out.endsWith("-") && out.length > 0) out += "-";
    if (out.length >= max) break;
  }
  return out.replace(/-+$/, "");
}

function trimChars(s: string, chars: string, start: boolean, end: boolean): string {
  let a = 0;
  let b = s.length;
  if (start) while (a < b && chars.includes(s[a]!)) a++;
  if (end) while (b > a && chars.includes(s[b - 1]!)) b--;
  return s.slice(a, b);
}

/** `aai_git::pr::sanitize_branch`. Returns `null` when nothing usable is left. */
export function sanitizeBranch(raw: string): string | null {
  const segments: string[] = [];
  for (const seg of raw.split("/")) {
    let s = "";
    for (const c of seg) {
      if (/^[A-Za-z0-9_-]$/.test(c) || (c === "." && !s.endsWith("."))) s += c;
      else if (!s.endsWith("-")) s += "-";
    }
    s = trimChars(s, "-.", true, true);
    while (s.endsWith(".lock")) s = trimChars(s.slice(0, -".lock".length), "-.", false, true);
    if (s) segments.push(s);
  }
  const name = segments.join("/");
  if (!name || name === "HEAD") return null;
  return trimChars(name.length > 200 ? name.slice(0, 200) : name, "/-.", false, true);
}

/** A name git accepts and the backend would itself produce (`branches::is_git_safe`). */
export function isGitSafe(name: string): boolean {
  return name.length <= 255 && sanitizeBranch(name) === name;
}

export interface BranchVars {
  employee: string;
  /** A task UUID; `{task-id}` is its last 8 hex digits. */
  task_id: string;
  task_title: string;
}

/** The sample the backend validates patterns with, and the preview shows. */
export const SAMPLE_VARS: BranchVars = {
  employee: "Ada Lovelace",
  task_id: "0195d2c8-7a3b-7c4d-8e9f-0123456789ab",
  task_title: "Fix the login form",
};

function lookup(name: string, v: BranchVars): string | null {
  switch (name) {
    case "employee":
      return slugify(v.employee, 30);
    case "task-slug":
      return slugify(v.task_title, 40);
    case "task-id": {
      const hex = v.task_id.replace(/-/g, "").toLowerCase();
      return hex.slice(-8);
    }
    default:
      return null;
  }
}

export type Rendered = { ok: true; name: string } | { ok: false; error: string };

const VAR_LIST = PATTERN_VARS.map((v) => `{${v}}`).join(", ");

/** `branches::render_pattern`: substitute variables in one pass, then make the name git-safe. */
export function renderPattern(pattern: string, vars: BranchVars): Rendered {
  let out = "";
  let rest = pattern;
  for (let open = rest.indexOf("{"); open >= 0; open = rest.indexOf("{")) {
    out += rest.slice(0, open);
    const after = rest.slice(open + 1);
    const close = after.indexOf("}");
    if (close < 0) return { ok: false, error: t("repositories.pattern.notClosed") };
    const name = after.slice(0, close);
    const value = lookup(name.trim(), vars);
    if (value === null) return { ok: false, error: t("repositories.pattern.notVariable", { name: `{${name}}`, vars: VAR_LIST }) };
    out += value;
    rest = after.slice(close + 1);
  }
  if (rest.includes("}")) return { ok: false, error: t("repositories.pattern.unmatched") };
  out += rest;
  const joined = out
    .split("/")
    .filter((s) => s.length > 0)
    .join("/");
  const name = sanitizeBranch(joined);
  if (name === null) return { ok: false, error: t("repositories.pattern.unusable") };
  if (name.length > MAX_BRANCH_LEN) return { ok: true, name: trimChars(name.slice(0, MAX_BRANCH_LEN), "-/.", false, true) };
  return { ok: true, name };
}

/** `branches::validate_pattern`. Returns the problem in plain words, or `null`. */
export function validatePattern(pattern: string): string | null {
  const p = pattern.trim();
  if (p.length === 0 || p.length > MAX_PATTERN_LEN) return t("repositories.pattern.length", { max: MAX_PATTERN_LEN });
  if (!p.includes("{task-slug}") && !p.includes("{task-id}")) {
    return t("repositories.pattern.needsTask", { slug: "{task-slug}", id: "{task-id}" });
  }
  const rendered = renderPattern(p, SAMPLE_VARS);
  if (!rendered.ok) return rendered.error;
  const literal = p.split("{")[0] ?? "";
  if (literal && !rendered.name.startsWith(trimChars(literal, "-", false, true))) {
    return t("repositories.pattern.prefixUnsafe", { prefix: literal, name: rendered.name });
  }
  return null;
}

/** What the settings form shows under the pattern field. */
export function patternPreview(pattern: string): { name: string | null; error: string | null } {
  const error = validatePattern(pattern);
  if (error) return { name: null, error };
  const r = renderPattern(pattern.trim(), SAMPLE_VARS);
  return r.ok ? { name: r.name, error: null } : { name: null, error: r.error };
}

/** A work branch name the backend accepts (no glob characters). */
export function validateWorkBranch(name: string): string | null {
  const n = name.trim();
  if (!n) return t("repositories.workBranch.choose");
  if (/[*?[]/.test(n)) return t("repositories.workBranch.isPattern", { name: n });
  if (!isGitSafe(n)) return t("repositories.workBranch.unsafe", { name: n });
  return null;
}

// ---- Settings --------------------------------------------------------------------

export function validateInterval(seconds: number): string | null {
  if (!Number.isInteger(seconds) || seconds < MIN_INTERVAL_SECS || seconds > MAX_INTERVAL_SECS) {
    return t("repositories.interval.invalid");
  }
  return null;
}

export function formatInterval(seconds: number): string {
  const preset = INTERVAL_OPTIONS.find((o) => o.value === seconds);
  if (preset) return preset.label;
  if (seconds % 3600 === 0) return plural("repositories.interval.hours", seconds / 3600);
  if (seconds % 60 === 0) return plural("repositories.interval.minutes", seconds / 60);
  return plural("repositories.interval.seconds", seconds);
}

/** `settings::valid_remote_name`, plus "not origin" (agents push to origin). */
export function validateUpstreamRemote(name: string): string | null {
  const n = name.trim();
  if (!n || n.length > 64 || n.startsWith("-") || n.startsWith(".") || !/^[A-Za-z0-9._-]+$/.test(n)) {
    return t("repositories.remote.invalid");
  }
  if (n === PUSH_REMOTE) return t("repositories.remote.notOrigin");
  return null;
}

export function validateMode(mode: RemoteMode): string | null {
  if (mode.mode === "direct") return null;
  const remote = validateUpstreamRemote(mode.upstream_remote);
  if (remote) return remote;
  const url = mode.upstream_url?.trim();
  if (url && !/^(https:\/\/|git@|ssh:\/\/)/.test(url)) return t("repositories.remote.badUrl");
  return null;
}

/** Why "Keep up to date" cannot be turned on, or `null` when it can. */
export function keepUpToDateBlocked(view: Pick<RepoSyncView, "has_local_clone" | "settings">): string | null {
  if (!view.settings.selected_for_agents) return t("repositories.keep.selectFirst");
  if (!view.has_local_clone) return t("repositories.keep.needsClone");
  return null;
}

/** The patch for the "Selected for agents" checkbox. Deselecting also stops "Keep up to date", as the backend does. */
export function selectionPatch(selected: boolean, current: Pick<RepoSyncView, "settings">): SettingsPatch {
  if (!selected && current.settings.keep_up_to_date) return { selected_for_agents: false, keep_up_to_date: false };
  return { selected_for_agents: selected };
}

/**
 * The patch that moves the work branch to `to`. Choosing the default branch
 * sends `""` (stored as "follow the default branch"), never `null`: the
 * backend reads a `null` patch field as "leave it" and would drop the change.
 */
export function workBranchPatch(to: string, defaultBranch: string): SettingsPatch {
  return { work_branch: to === defaultBranch ? "" : to };
}

/** Only the fields that differ, so a save never rewrites what the owner did not touch. */
export function diffSettings(before: RepoSyncView["settings"], draft: SettingsPatch): SettingsPatch {
  const out: SettingsPatch = {};
  if (draft.allow_new_branches !== undefined && draft.allow_new_branches !== before.allow_new_branches) out.allow_new_branches = draft.allow_new_branches;
  if (draft.branch_pattern !== undefined && draft.branch_pattern.trim() !== before.branch_pattern) out.branch_pattern = draft.branch_pattern.trim();
  if (draft.strategy !== undefined && draft.strategy !== before.strategy) out.strategy = draft.strategy;
  if (draft.interval_seconds !== undefined && draft.interval_seconds !== before.interval_seconds) out.interval_seconds = draft.interval_seconds;
  if (draft.mode !== undefined && !sameMode(draft.mode, before.mode)) out.mode = draft.mode;
  return out;
}

function sameMode(a: RemoteMode, b: RemoteMode): boolean {
  if (a.mode === "direct" || b.mode === "direct") return a.mode === b.mode;
  return a.upstream_remote.trim() === b.upstream_remote.trim() && (a.upstream_url?.trim() || null) === (b.upstream_url?.trim() || null);
}

export function isEmptyPatch(p: SettingsPatch): boolean {
  return Object.keys(p).length === 0;
}

// ---- Work-branch change confirmation ----------------------------------------------

export interface WorkBranchConfirmation {
  /** The change can be saved at all. */
  allowed: boolean;
  /** Why not, when not allowed. */
  blocker: string | null;
  /** Ask the owner before saving (always, for a real change). */
  needsConfirmation: boolean;
  /** Open agent PRs/branches on the current work branch; they stay there unless retargeted. */
  affected: OpenAgentBranch[];
  affectedPrs: number;
  summary: string;
}

/** Rule: never switch silently. A missing branch blocks; open PRs are listed and stay where they are unless the owner retargets them. */
export function workBranchConfirmation(preview: WorkBranchPreview): WorkBranchConfirmation {
  const affected = preview.open_on_previous;
  const affectedPrs = affected.filter((b) => b.pr_number !== null).length;
  if (preview.from === preview.to) {
    return { allowed: false, blocker: t("repositories.workBranch.already", { branch: preview.to }), needsConfirmation: false, affected: [], affectedPrs: 0, summary: "" };
  }
  const nameProblem = validateWorkBranch(preview.to);
  if (nameProblem || !preview.exists_on_remote) {
    return {
      allowed: false,
      blocker: nameProblem ?? t("repositories.workBranch.notOnRemote", { branch: preview.to }),
      needsConfirmation: false,
      affected,
      affectedPrs,
      summary: "",
    };
  }
  const summary =
    affected.length === 0
      ? t("repositories.workBranch.summaryNone", { to: preview.to, from: preview.from })
      : t("repositories.workBranch.summary", {
          to: preview.to,
          from: preview.from,
          prs: plural("repositories.workBranch.openPrs", affectedPrs),
          branches: plural("repositories.workBranch.branchesNoPr", affected.length - affectedPrs),
        });
  return { allowed: true, blocker: null, needsConfirmation: true, affected, affectedPrs, summary };
}

// ---- CI badges ---------------------------------------------------------------------

export type CiBadgeKind = "passing" | "failing" | "running" | "cancelled" | "infrastructure" | "action_required" | "no_ci" | "not_checked";

export interface CiBadge {
  kind: CiBadgeKind;
  label: string;
  tone: Tone;
  /** Longer explanation for a tooltip. */
  title: string;
}

/** One badge per CI state. `null` (no status known for a PR) reads as "Not checked". */
export function ciBadge(state: CiState | null | undefined): CiBadge {
  switch (state) {
    case "passed":
      return ciOf("passing", "ok");
    case "failed":
      return ciOf("failing", "danger");
    case "pending":
      return ciOf("running", "accent");
    case "cancelled":
      return ciOf("cancelled", "neutral");
    case "infrastructure":
      return ciOf("infrastructure", "warn");
    case "action_required":
      return ciOf("action_required", "warn");
    case "none":
      return ciOf("no_ci", "neutral");
    default:
      return ciOf("not_checked", "neutral");
  }
}

function ciOf(kind: CiBadgeKind, tone: Tone): CiBadge {
  return { kind, label: t(`repositories.ci.${kind}.label`), tone, title: t(`repositories.ci.${kind}.title`) };
}

/** "Attempt 2 of 3", with a warning when the cap was reached. */
export function attemptsLabel(s: Pick<PrCiStatus, "attempts" | "max_attempts" | "owner_notified_at">): { text: string; tone: Tone } | null {
  if (s.attempts <= 0) return null;
  const capped = s.attempts >= s.max_attempts;
  return {
    text: t(capped ? "repositories.ci.attemptsUsed" : "repositories.ci.attempt", { n: s.attempts, max: s.max_attempts }),
    tone: capped ? "danger" : "neutral",
  };
}

export interface AgentBranchRow {
  branch: OpenAgentBranch;
  ci: PrCiStatus | null;
  badge: CiBadge | null;
  /** Based on another branch than the current work branch. */
  offBase: boolean;
}

/** Agent branches with their PR's CI status; failing first, then running, then by PR number. */
export function agentBranchRows(branches: readonly OpenAgentBranch[], statuses: readonly PrCiStatus[], workBranch: string): AgentBranchRow[] {
  const byPr = new Map<number, PrCiStatus>();
  for (const s of statuses) if (!s.closed) byPr.set(s.pr_number, s);
  const rank: Record<CiBadgeKind, number> = { failing: 0, action_required: 1, infrastructure: 2, running: 3, cancelled: 4, not_checked: 5, no_ci: 6, passing: 7 };
  const rows = branches.map((b): AgentBranchRow => {
    const ci = b.pr_number !== null ? (byPr.get(b.pr_number) ?? null) : null;
    return { branch: b, ci, badge: b.pr_number !== null ? ciBadge(ci?.state) : null, offBase: b.base_branch !== workBranch };
  });
  return rows.sort((a, b) => {
    const ra = a.badge ? rank[a.badge.kind] : 9;
    const rb = b.badge ? rank[b.badge.kind] : 9;
    if (ra !== rb) return ra - rb;
    return (b.branch.pr_number ?? 0) - (a.branch.pr_number ?? 0) || a.branch.branch.localeCompare(b.branch.branch);
  });
}

// ---- Stale branch cleanup -----------------------------------------------------------

/** A stale branch can be offered for cleanup unless an agent worktree still uses it. */
export function cleanupEligibility(b: StaleBranch): { allowed: boolean; reason: string | null } {
  if (b.has_active_worktree) return { allowed: false, reason: t("repositories.stale.inUse") };
  if (!b.on_remote && !b.local) return { allowed: false, reason: t("repositories.stale.gone") };
  return { allowed: true, reason: null };
}

export function cleanupCandidates(stale: readonly StaleBranch[]): string[] {
  return stale.filter((b) => cleanupEligibility(b).allowed).map((b) => b.branch);
}

export function whereLabel(b: Pick<StaleBranch, "on_remote" | "local">): string {
  if (b.on_remote && b.local) return t("repositories.where.both");
  if (b.on_remote) return t("repositories.where.remote");
  if (b.local) return t("repositories.where.local");
  return t("repositories.where.nowhere");
}

// ---- Sync plans and outcomes ---------------------------------------------------------

export function branchClassLabel(c: BranchClass): { label: string; tone: Tone; detail: string | null } {
  switch (c.class) {
    case "up_to_date":
      return { label: t("repositories.class.upToDate"), tone: "ok", detail: null };
    case "fast_forward":
      return { label: t("repositories.class.fastForward"), tone: "ok", detail: t("repositories.class.fastForwardDetail") };
    case "clean_rebase":
      return { label: t("repositories.class.cleanRebase"), tone: "ok", detail: t("repositories.class.cleanRebaseDetail") };
    case "conflicts":
      return { label: t("repositories.class.conflicts"), tone: "warn", detail: c.files.join(", ") };
    case "busy":
      return { label: t("repositories.class.deferred"), tone: "neutral", detail: c.reason };
    case "not_agent_owned":
      return { label: t("repositories.class.notTouched"), tone: "neutral", detail: c.reason };
    case "needs_owner":
      return { label: t("repositories.class.employeeAsked"), tone: "warn", detail: c.reason };
    case "lease_mismatch":
      return { label: t("repositories.class.leaseMismatch"), tone: "danger", detail: t("repositories.class.leaseMismatchDetail", { expected: shortSha(c.expected), found: shortSha(c.found) }) };
    case "push_blocked":
      return { label: t("repositories.class.pushBlocked"), tone: "danger", detail: c.reason };
    case "needs_approval":
      return { label: t("repositories.class.needsApproval"), tone: "warn", detail: t("repositories.class.needsApprovalDetail") };
    case "other_base":
      return { label: t("repositories.class.otherBase"), tone: "neutral", detail: t("repositories.class.otherBaseDetail", { base: c.base }) };
    case "pending_retarget":
      return { label: t("repositories.class.beingMoved"), tone: "accent", detail: t("repositories.class.beingMovedDetail", { from: c.from, to: c.to }) };
  }
}

export function outcomeLabel(o: Outcome): { label: string; tone: Tone; detail: string | null } {
  switch (o.outcome) {
    case "up_to_date":
      return { label: t("repositories.class.upToDate"), tone: "ok", detail: null };
    case "updated": {
      const how = o.how === "fast_forward" ? "movedForward" : o.how === "rebased" ? "rebased" : "merged";
      return { label: t(`repositories.outcome.${how}${o.pushed ? "Pushed" : ""}`), tone: "ok", detail: t("repositories.outcome.nowAt", { sha: shortSha(o.head) }) };
    }
    case "deferred":
      return { label: t("repositories.class.deferred"), tone: "neutral", detail: o.reason };
    case "rebase_task": {
      const why =
        o.reason.kind === "conflicts"
          ? t("repositories.outcome.conflictsIn", { files: o.reason.files.join(", ") })
          : t(o.reason.kind === "lease_failed" ? "repositories.outcome.leaseFailed" : "repositories.outcome.noWorktree");
      return { label: t(o.created ? "repositories.outcome.rebaseAsked" : "repositories.outcome.rebaseAlready"), tone: "warn", detail: why };
    }
    case "awaiting_approval":
      return { label: t("repositories.outcome.awaitingApproval"), tone: "warn", detail: o.request };
    case "blocked":
      return { label: t("repositories.outcome.blocked"), tone: "danger", detail: o.reason };
    case "not_agent_owned":
      return { label: t("repositories.class.notTouched"), tone: "neutral", detail: o.reason };
    case "failed":
      return { label: t("repositories.outcome.failed"), tone: "danger", detail: o.error };
  }
}

export function runSummary(run: SyncRun): { updated: number; asked: number; problems: number; other: number } {
  let updated = 0;
  let asked = 0;
  let problems = 0;
  let other = 0;
  for (const o of run.outcomes) {
    if (o.outcome.outcome === "updated") updated++;
    else if (o.outcome.outcome === "rebase_task" || o.outcome.outcome === "awaiting_approval") asked++;
    else if (o.outcome.outcome === "failed" || o.outcome.outcome === "blocked") problems++;
    else other++;
  }
  return { updated, asked, problems, other };
}

export function shortSha(sha: string | null | undefined): string {
  return sha ? sha.slice(0, 7) : "—";
}

/** One line for the list: whether polling is healthy. */
export function syncHealth(view: Pick<RepoSyncView, "settings" | "state" | "has_local_clone">): { label: string; tone: Tone } {
  const s = view.state;
  if (!view.settings.selected_for_agents) return { label: t("repositories.health.notUsed"), tone: "neutral" };
  if (!view.has_local_clone) return { label: t("repositories.health.noClone"), tone: "warn" };
  if (s.stopped_at) return { label: s.stopped_reason ? t("repositories.health.stoppedBecause", { reason: s.stopped_reason }) : t("repositories.health.stopped"), tone: "danger" };
  if (s.consecutive_failures > 0) return { label: s.last_error ? t("repositories.health.failedBecause", { error: s.last_error }) : t("repositories.health.failed"), tone: "warn" };
  if (!view.settings.keep_up_to_date) return { label: t("repositories.health.notKept"), tone: "neutral" };
  return { label: t("repositories.health.kept"), tone: "ok" };
}

// ---- Connect a repository ---------------------------------------------------------------

/** Accepts `owner/name`, `https://host/owner/name(.git)` and `git@host:owner/name.git`. */
export function parseRepoInput(text: string): { owner: string; name: string } | null {
  let t = text.trim();
  if (!t) return null;
  t = t.replace(/^git@[^:]+:/, "").replace(/^[a-z]+:\/\/[^/]+\//i, "");
  t = t.replace(/\.git$/i, "").replace(/\/+$/, "");
  const parts = t.split("/");
  if (parts.length !== 2) return null;
  const [owner, name] = parts as [string, string];
  const ok = (s: string) => /^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,99})$/.test(s) && s !== "." && s !== "..";
  return ok(owner) && ok(name) ? { owner, name } : null;
}

/** A clone location under `base`, named after the repository. */
export function suggestClonePath(base: string, name: string): string {
  const b = base.trim().replace(/[\\/]+$/, "");
  if (!b || !name) return "";
  const sep = b.includes("\\") ? "\\" : "/";
  return `${b}${sep}${name}`;
}

/** A full folder path (drive, UNC or root), without `..`. `example` is shown in the message. */
export function validateFolder(path: string, example: string): string | null {
  const p = path.trim();
  if (!p) return t("repositories.folder.choose");
  if (!/^(?:[A-Za-z]:[\\/]|\\\\|\/)/.test(p)) return t("repositories.folder.fullPath", { example });
  if (p.split(/[\\/]/).includes("..")) return t("repositories.folder.noDotDot");
  return null;
}

export function validateClonePath(path: string): string | null {
  return validateFolder(path, "C:\\Code\\AmericasM");
}

// ---- Check plan editing -----------------------------------------------------------------

export function derivedFrom(s: SourceRef): string {
  return t("repositories.derivedFrom", { where: `${s.file}:${s.line}` });
}

export function moveStep(steps: readonly CheckStep[], from: number, to: number): CheckStep[] {
  if (from < 0 || from >= steps.length || to < 0 || to >= steps.length || from === to) return [...steps];
  const next = [...steps];
  const [s] = next.splice(from, 1);
  next.splice(to, 0, s!);
  return next;
}

export function updateStep(steps: readonly CheckStep[], id: string, change: Partial<CheckStep>): CheckStep[] {
  return steps.map((s) => (s.id === id ? { ...s, ...change } : s));
}

export function removeStep(steps: readonly CheckStep[], id: string): CheckStep[] {
  return steps.filter((s) => s.id !== id);
}

/** A free `check-N` id. */
export function nextStepId(steps: readonly CheckStep[]): string {
  const used = new Set(steps.map((s) => s.id));
  for (let n = steps.length + 1; ; n++) if (!used.has(`check-${n}`)) return `check-${n}`;
}

/** A new, owner-written step: disabled until the command is filled in, no sources. */
export function newStep(steps: readonly CheckStep[]): CheckStep {
  return {
    id: nextStepId(steps),
    title: t("repositories.plan.newCheck"),
    command: "",
    shell: "direct",
    env: {},
    working_directory: null,
    trigger: { when: "always" },
    kind: "other",
    enabled: false,
    needs_review: null,
    sources: [],
    test_args: [],
  };
}

function validEnvName(name: string): boolean {
  return name.length <= 128 && /^[A-Za-z_][A-Za-z0-9_]*$/.test(name);
}

function safeRelative(path: string): boolean {
  const p = path.replace(/\\/g, "/");
  return p.length > 0 && !p.startsWith("/") && !p.includes(":") && p.split("/").every((s) => s !== "..");
}

/** `CheckPlan::validate`, per step. Keys: step id, or "" for the plan. */
export function validatePlan(plan: Pick<CheckPlan, "version" | "steps">): Record<string, string> {
  const errors: Record<string, string> = {};
  if (plan.version !== PLAN_VERSION) errors[""] = t("repositories.plan.badVersion", { version: plan.version });
  if (plan.steps.length > MAX_STEPS) errors[""] = t("repositories.plan.tooMany", { max: MAX_STEPS });
  const ids = new Set<string>();
  for (const s of plan.steps) {
    const set = (m: string) => {
      if (!errors[s.id]) errors[s.id] = m;
    };
    if (!s.id.trim() || s.id.length > 64 || ids.has(s.id)) set(t("repositories.plan.badId"));
    ids.add(s.id);
    if (!s.command.trim()) set(t("repositories.plan.emptyCommand"));
    else if (s.command.length > MAX_COMMAND_CHARS) set(t("repositories.plan.longCommand", { max: MAX_COMMAND_CHARS }));
    if (s.command.includes("\0")) set(t("repositories.plan.nul"));
    for (const k of Object.keys(s.env)) if (!validEnvName(k)) set(t("repositories.plan.badEnv", { name: k }));
    if (s.working_directory !== null && !safeRelative(s.working_directory)) set(t("repositories.plan.badFolder"));
    if (s.trigger.when === "paths_changed" && s.trigger.globs.length === 0) set(t("repositories.plan.noGlobs"));
  }
  return errors;
}

export function stepsKey(steps: readonly CheckStep[]): string {
  return JSON.stringify(steps);
}

export function triggerLabel(trigger: CheckStep["trigger"]): string {
  if (trigger.when === "always") return t("repositories.trigger.always");
  if (trigger.when === "manual") return t("repositories.trigger.manual");
  return t("repositories.trigger.paths", { globs: trigger.globs.join(", ") });
}

// ---- Build settings and prerequisites ----------------------------------------------------

export type BuildField = "target_dir" | "max_parallel_builds" | "min_free_disk_gb";

/** `BuildSettings::validate`. Both numbers are `u32` in the backend, so whole numbers only. */
export function validateBuild(b: BuildSettings): Partial<Record<BuildField, string>> {
  const out: Partial<Record<BuildField, string>> = {};
  if (b.target_dir !== null && b.target_dir.trim() !== "") {
    const problem = validateFolder(b.target_dir, "D:\\Builds");
    if (problem) out.target_dir = problem;
  }
  if (!Number.isInteger(b.max_parallel_builds) || b.max_parallel_builds < 1 || b.max_parallel_builds > MAX_PARALLEL_BUILDS) {
    out.max_parallel_builds = t("repositories.between", { min: 1, max: MAX_PARALLEL_BUILDS });
  }
  if (!Number.isInteger(b.min_free_disk_gb) || b.min_free_disk_gb < 0 || b.min_free_disk_gb > MAX_DISK_GUARD_GB) {
    out.min_free_disk_gb = t("repositories.build.diskRange", { max: MAX_DISK_GUARD_GB });
  }
  return out;
}

/** The disk guard would refuse a build right now. */
export function diskGuardTripped(b: BuildSettings, freeDiskGb: number | null): boolean {
  return freeDiskGb !== null && freeDiskGb < b.min_free_disk_gb;
}

export function sameBuild(a: BuildSettings, b: BuildSettings): boolean {
  return (a.target_dir?.trim() || null) === (b.target_dir?.trim() || null) && a.max_parallel_builds === b.max_parallel_builds && a.min_free_disk_gb === b.min_free_disk_gb;
}

/** The CI-watch attempts field (`WatchSettings.max_fix_attempts`, 1 to 10). */
export function validateFixAttempts(n: number): string | null {
  return Number.isInteger(n) && n >= MIN_CI_FIX_ATTEMPTS && n <= MAX_CI_FIX_ATTEMPTS ? null : t("repositories.between", { min: MIN_CI_FIX_ATTEMPTS, max: MAX_CI_FIX_ATTEMPTS });
}

/** The backend refused a save because the record changed meanwhile (`AppError.code === "conflict"`). */
export function isConflict(error: unknown): boolean {
  return typeof error === "object" && error !== null && (error as { code?: unknown }).code === "conflict";
}

export function prereqLabel(k: PrereqKind): string {
  const v = (name: string, version: string | null) => (version ? `${name} ${version}` : name);
  switch (k.kind) {
    case "rust": {
      const extras = [...k.components, ...k.targets];
      return `${v("Rust", k.toolchain)}${extras.length ? ` (${extras.join(", ")})` : ""}`;
    }
    case "dotnet":
      return v(".NET SDK", k.version);
    case "node":
      return v("Node", k.version);
    case "python":
      return v("Python", k.version);
    case "java":
      return v("Java", k.version);
    case "go":
      return v("Go", k.version);
    case "other":
      return k.action;
  }
}

/** `PrereqReport::missing`: the tools that are not there or too old. */
export function missingPrereqs(report: PrereqReport | null): PrereqStatus[] {
  return report ? report.items.filter((i) => !i.ok) : [];
}

/** An install recipe exists, so the install popup can offer it. */
export function canInstall(p: PrereqStatus): boolean {
  return INSTALLABLE_PREREQS.includes(p.id);
}

export function missingLabel(p: PrereqStatus): string {
  if (p.found) return p.required ? t("repositories.prereq.tooOld", { name: p.name, found: p.found, required: p.required }) : t("repositories.prereq.tooOldNewer", { name: p.name, found: p.found });
  return p.required ? t("repositories.prereq.missingVersion", { name: p.name, required: p.required }) : t("repositories.prereq.missing", { name: p.name });
}

// ---- Views ------------------------------------------------------------------------------

/** The list row after a saved settings change (before the list is read again). */
export function applySettings(view: RepoSyncView, after: RepoSyncView["settings"]): RepoSyncView {
  return { ...view, settings: after, work_branch: after.work_branch ?? view.default_branch };
}

/** `Toolchains::languages`. */
export function languagesOf(t: Toolchains): string[] {
  const out: string[] = [];
  if (t.cargo) out.push("Rust");
  if (t.dotnet) out.push("C# / .NET");
  if (t.node.length > 0) out.push("JavaScript / Node");
  if (t.lua_files > 0) out.push("Lua");
  if (t.python) out.push("Python");
  if (t.powershell_scripts > 0) out.push("PowerShell");
  if (t.docker.length > 0) out.push("Docker");
  return out;
}

/** `BranchInfo::target_branch`, with where it came from. */
export function targetBranch(p: ProjectProfile): { branch: string | null; source: SourceRef | null } {
  if (p.branches.contribution_branch) return { branch: p.branches.contribution_branch.value, source: p.branches.contribution_branch.source };
  return { branch: p.branches.default_branch, source: null };
}

export function commitStyleLabel(c: CommitConvention): string {
  if (c.style === "freeform") return t("repositories.commit.none");
  const template = c.template?.value ?? t("repositories.commit.defaultTemplate");
  return t(c.scope === "expected" ? "repositories.commit.conventionalScope" : "repositories.commit.conventional", { template });
}

export function employeeName(names: ReadonlyMap<string, string>, id: string | null): string {
  if (!id) return t("repositories.employee.none");
  return names.get(id) ?? t("repositories.employee.unknown", { id: id.slice(0, 8) });
}
