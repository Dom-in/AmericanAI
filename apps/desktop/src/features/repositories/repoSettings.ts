/** Sync-settings validation and patches, and the work-branch change confirmation. */
import type { OpenAgentBranch, RemoteMode, RepoSyncView, SettingsPatch, WorkBranchPreview } from "./types";
import { t, plural } from "@/lib/i18n";
import { INTERVAL_OPTIONS, MAX_INTERVAL_SECS, MIN_INTERVAL_SECS, PUSH_REMOTE } from "./repoLimits";
import { validateWorkBranch } from "./branchNames";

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

/**
 * An ssh address by git's own rule, exactly as aai-git's `is_ssh_remote`
 * (both are tested against crates/aai-git/src/local/ssh_addresses.json), for
 * the exact string: a URL with an ssh scheme, or anything with a colon before
 * the first '/' ('\\' does not count) that does not start with a drive letter. AmericanAI reaches repositories over https with a token
 * and refuses these.
 */
export function isSshRemote(url: string): boolean {
  const u = url;
  const scheme = /^([a-z0-9][a-z0-9+.-]*):\/\//i.exec(u);
  if (scheme) return ["ssh", "git+ssh", "ssh+git"].includes((scheme[1] ?? "").toLowerCase());
  const colon = u.indexOf(":");
  if (colon < 0) return false;
  const slash = u.indexOf("/");
  const drive = colon === 1 && /^[a-z]/i.test(u);
  return !((slash >= 0 && slash < colon) || drive);
}

/** A git error that comes from ssh (an existing copy whose remote is an ssh address). */
export function isSshFailure(error: string | null | undefined): boolean {
  return !!error && /ssh addresses are not supported|permission denied \((publickey|password|keyboard)|host key verification failed|ssh: |kex_exchange|no more authentication methods|cannot run ssh/i.test(error);
}

export function validateMode(mode: RemoteMode): string | null {
  if (mode.mode === "direct") return null;
  const remote = validateUpstreamRemote(mode.upstream_remote);
  if (remote) return remote;
  const raw = mode.upstream_url ?? "";
  const url = raw.trim();
  if (url && isSshRemote(url)) return t("repositories.remote.ssh");
  // git is given the address exactly as saved: no spaces around it.
  if (url && raw !== url) return t("repositories.remote.badUrl");
  if (url && !/^https:\/\//i.test(url)) return t("repositories.remote.badUrl");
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
