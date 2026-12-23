/**
 * "When the limit is reached": what the employee's page and the task's page say, and how the
 * owner's ordered list of backups changes. The rules themselves are kept in the app's core;
 * this only shows them.
 */
import type { Backup, BackupCost, BackupView, HandoverView, LimitPlan, LimitPlanView, Unusable } from "@/lib/api-ext-agents";
import { appName } from "@/features/external-agents/logic";
import { formatDateTime } from "@/lib/format";
import { t } from "@/lib/i18n";

/** At most this many backups, as the app allows. */
export const MAX_BACKUPS = 5;

export const sameBackup = (a: Backup, b: Backup): boolean =>
  a.kind === "app" && b.kind === "app" ? a.agent === b.agent : a.kind === "model" && b.kind === "model" && a.account_id === b.account_id && a.model_id === b.model_id;

export const backupKey = (b: Backup): string => (b.kind === "app" ? `app:${b.agent}` : `model:${b.account_id}:${b.model_id}`);

/** The plan as the screen shows it, ready to save. */
export const planOf = (view: Pick<LimitPlanView, "at_limit" | "backups">): LimitPlan => ({ at_limit: view.at_limit, backups: view.backups.map((b) => b.backup) });

/** Moves the backup at `index` one place up (`-1`) or down (`1`); out of range changes nothing. */
export function moved(list: readonly Backup[], index: number, by: -1 | 1): Backup[] {
  const to = index + by;
  if (index < 0 || index >= list.length || to < 0 || to >= list.length) return [...list];
  const next = [...list];
  const [item] = next.splice(index, 1);
  if (item) next.splice(to, 0, item);
  return next;
}

export const without = (list: readonly Backup[], index: number): Backup[] => list.filter((_, i) => i !== index);

/** Adds `b` at the end, unless it is there already or the list is full. */
export function withAdded(list: readonly Backup[], b: Backup): Backup[] {
  if (list.length >= MAX_BACKUPS || list.some((x) => sameBackup(x, b))) return [...list];
  return [...list, b];
}

/** Refused when the list is saved: never offered to be added. */
const NEVER: readonly Unusable[] = ["same_vendor", "not_found", "not_key_or_local", "unknown_vendor", "owner_only"];

/** What may still be added: never another account of the same vendor, an app whose company is unknown, or anything twice. */
export const addable = (choices: readonly BackupView[], chosen: readonly Backup[]): BackupView[] =>
  choices.filter((c) => !(c.unusable && NEVER.includes(c.unusable)) && !chosen.some((b) => sameBackup(b, c.backup)));

/** Shown under the choices: the ones that can never be a backup, and why. */
export const refused = (choices: readonly BackupView[]): BackupView[] => choices.filter((c) => c.unusable && NEVER.includes(c.unusable));

/**
 * A backup's name in the owner's language: a built-in app by the same name as everywhere else, a
 * model as "account / model" (practice mode by that name). The backend's English is the fallback.
 */
export function backupName(v: Pick<BackupView, "name" | "preset" | "model">): string {
  if (v.model) return `${v.model.provider === "mock" ? t("chat.practiceMode") : v.model.account} / ${v.model.model_id}`;
  return appName(v.name, v.preset);
}

/** The app the employee works through, by the same name as everywhere else. */
export const planAgentName = (view: Pick<LimitPlanView, "agent_name" | "agent_preset">): string => appName(view.agent_name ?? "", view.agent_preset);

export function costText(cost: BackupCost | null): string {
  return t(cost ? `limitBackup.cost.${cost}` : "limitBackup.cost.unknown");
}

/** Why a backup cannot carry on, with the reset it reported for a limit of its own. */
export function unusableText(view: Pick<BackupView, "unusable" | "resets_at">, agentName: string): string | null {
  if (!view.unusable) return null;
  if (view.unusable === "at_limit") return view.resets_at ? t("limitBackup.unusable.at_limit", { time: formatDateTime(view.resets_at) }) : t("limitBackup.unusable.at_limit_unknown");
  return t(`limitBackup.unusable.${view.unusable}`, { app: agentName });
}

/** Why the controls are switched off, or null when the person may change them. */
export function lockedWhy(view: Pick<LimitPlanView, "may_change" | "agent">): string | null {
  if (!view.agent) return t("limitBackup.noApp");
  if (!view.may_change) return t("limitBackup.ownerOnly");
  return null;
}

/** "Codex carries on until Claude Code's limit resets at 14:00". */
export function handoverLine(h: Pick<HandoverView, "to_name" | "from_name" | "until">): string {
  return h.until ? t("limitBackup.handover", { to: h.to_name, from: h.from_name, time: formatDateTime(h.until) }) : t("limitBackup.handoverUnknown", { to: h.to_name, from: h.from_name });
}
