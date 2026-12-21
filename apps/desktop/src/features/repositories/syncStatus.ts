/** CI badges, agent branches, stale-branch cleanup and sync plan / outcome labels. */
import type { BranchClass, CiState, OpenAgentBranch, Outcome, PrCiStatus, RepoSyncView, StaleBranch, SyncRun } from "./types";
import { t } from "@/lib/i18n";
import { type Tone } from "./repoLimits";
import { isSshFailure } from "./repoSettings";

// ---- CI badges ---------------------------------------------------------------------

export type CiBadgeKind = "passing" | "failing" | "running" | "cancelled" | "infrastructure" | "action_required" | "partly_read" | "no_ci" | "not_checked";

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
    case "partly_read":
      return ciOf("partly_read", "warn");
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
  const rank: Record<CiBadgeKind, number> = { failing: 0, action_required: 1, infrastructure: 2, running: 3, cancelled: 4, partly_read: 5, not_checked: 6, no_ci: 7, passing: 8 };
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
  if ((s.stopped_at || s.consecutive_failures > 0) && (isSshFailure(s.last_error) || isSshFailure(s.stopped_reason))) return { label: t("repositories.health.ssh"), tone: s.stopped_at ? "danger" : "warn" };
  if (s.stopped_at) return { label: s.stopped_reason ? t("repositories.health.stoppedBecause", { reason: s.stopped_reason }) : t("repositories.health.stopped"), tone: "danger" };
  if (s.consecutive_failures > 0) return { label: s.last_error ? t("repositories.health.failedBecause", { error: s.last_error }) : t("repositories.health.failed"), tone: "warn" };
  if (!view.settings.keep_up_to_date) return { label: t("repositories.health.notKept"), tone: "neutral" };
  return { label: t("repositories.health.kept"), tone: "ok" };
}
