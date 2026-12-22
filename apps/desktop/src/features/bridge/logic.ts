import type { Task } from "@/lib/api";
import type { BridgeStatus, HandOver, LocalAddress, PairedComputer, WorkModel, WorkRules } from "@/lib/api-bridge";

/** Nothing was ever linked or switched on here. */
export const isNew = (s: BridgeStatus): boolean => !s.on && !s.main && s.computers.length === 0;

export const allComputers = (s: BridgeStatus): PairedComputer[] => (s.main ? [s.main, ...s.computers] : s.computers);

/** The address the owner most likely wants: the one in use, then the home network's. */
export function suggestedAddress(s: Pick<BridgeStatus, "listening" | "addresses">): string {
  const now = s.listening?.split(":")[0];
  const pick = s.addresses.find((a) => a.ip === now) ?? s.addresses.find((a) => a.main) ?? s.addresses[0];
  return pick?.ip ?? "";
}

/** "192.168.1.5 (Wi-Fi)"; the adapter tells a home network from a virtual one. */
export const addressLabel = (a: LocalAddress): string => (a.adapter ? `${a.ip} (${a.adapter})` : a.ip);

/** Whether the code that was shown has run out. */
export const codeExpired = (expiresAt: string, now: Date): boolean => new Date(expiresAt).getTime() <= now.getTime();

/** What the owner has filled in so far for the work of a main PC. */
export interface WorkDraft {
  folder: string;
  changeFiles: boolean;
  /** `modelKey`, or empty for the first one. */
  model: string;
  paid: boolean;
  limit: string;
}

export const modelKey = (m: { account_id: string; model_id: string }): string => `${m.account_id}/${m.model_id}`;

/** Models that are not on this PC are offered only once the owner allowed paid accounts. */
export const workModels = (models: WorkModel[], paid: boolean): WorkModel[] => models.filter((m) => paid !== m.on_this_computer);

/** The model that is picked, or the first one. */
export const chosenModel = (d: WorkDraft, choice: WorkModel[]): WorkModel | undefined => choice.find((m) => modelKey(m) === d.model) ?? choice[0];

/** The finished terms, or null while something is missing. */
export function workRules(d: WorkDraft, choice: WorkModel[], names: Pick<WorkRules, "company_name" | "employee_name" | "employee_title">): WorkRules | null {
  const model = chosenModel(d, choice);
  const limit = Number(d.limit);
  if (!model?.tools_checked || d.folder.trim() === "" || (d.paid && !(limit > 0))) return null;
  return { folder: d.folder.trim(), change_files: d.changeFiles, account_id: model.account_id, model_id: model.model_id, paid: d.paid, monthly_limit_usd: d.paid ? limit : null, ...names };
}

/** The other PC has the task now. */
export const isAway = (h: HandOver | null | undefined): boolean => h != null && ["sent", "asking", "working", "needs_owner"].includes(h.stage);

/** Linked PCs that could do this task right now: only one that was given to an employee and has not started. */
export const takers = (s: BridgeStatus, task: Pick<Task, "status" | "assignee">): PairedComputer[] =>
  task.status === "assigned" && task.assignee && !s.stopped ? s.computers.filter((c) => c.connected && !c.waiting && c.tasks_allowed) : [];
