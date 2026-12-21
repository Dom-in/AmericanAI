/**
 * The destructive-command guard's settings (aai-app guard_settings.rs;
 * src-tauri commands/grants.rs). The guard is always on: the only change the
 * desk can make is adding extra "always ask" patterns, which the backend
 * authorises (a signed-in person with `policy.change`) and audits.
 * Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";

/** `DestructiveKind`, snake_case. */
export type GuardKind =
  | "recursive_delete"
  | "many_files"
  | "discard_changes"
  | "clean_untracked"
  | "force_push"
  | "drop_data"
  | "format"
  | "uninstall"
  | "unreadable"
  | "owner_pattern"
  | (string & {});

/** `GuardRule`: one kind of command the guard always asks about. */
export interface GuardRule {
  kind: GuardKind;
  /** Backend English, used when this build has no translation for the kind. */
  description: string;
}

/** `GuardHold`: a call the guard held for a person. */
export interface GuardHold {
  approval_id: string;
  at: IsoDateTime;
  tool: string | null;
  /** The approval card's text (backend English). */
  note: string;
  status: "pending" | "approved" | "rejected" | "executed" | null;
}

/** `GuardOverview`. */
export interface GuardOverview {
  /** Always true: the guard has no off switch. */
  always_on: boolean;
  rules: GuardRule[];
  extra_patterns: string[];
  max_patterns: number;
  recent_holds: GuardHold[];
}

export const guardApi = {
  overview: () => call<GuardOverview>("guard_overview"),
  /** Replace the extra patterns; returns them as stored (lowercase, one space between words). */
  setPatterns: (patterns: string[]) => call<string[]>("guard_set_patterns", { patterns }),
};

export type GuardApi = typeof guardApi;

/** Same checks as `ExtraPattern::parse`, so the form can say what is wrong before saving. */
export function patternProblem(text: string): "empty" | "wildcard" | "words" | "long" | null {
  const words = text.trim().split(/\s+/).filter(Boolean);
  if (words.length === 0) return "empty";
  if (words[0] === "*") return "wildcard";
  if (words.length > 8) return "words";
  if (words.some((w) => [...w].length > 64)) return "long";
  return null;
}
