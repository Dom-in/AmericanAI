/**
 * The "On event" form of the Automations screen (aai-automation hooks.rs,
 * aai-app automations/hooks.rs). Pure: builds the `HookSpec` the backend
 * takes and says what is still missing. The backend checks everything again.
 */
import type { CompanyId } from "@/lib/api";
import type { WorkflowId } from "@/lib/api-automations";

/** `OwnerEvent`. */
export const OWNER_EVENTS = ["task_done", "pr_opened", "ci_failed", "budget_warning", "run_needs_attention"] as const;
export type OwnerEvent = (typeof OWNER_EVENTS)[number];
/** These only happen in a connected repository. */
const CODE_EVENTS: ReadonlySet<OwnerEvent> = new Set(["pr_opened", "ci_failed"]);
/** The events to choose from; without code nobody is offered one that could never happen. */
export const ownerEvents = (code: boolean): OwnerEvent[] => OWNER_EVENTS.filter((e) => code || !CODE_EVENTS.has(e));

export const HOOK_ACTIONS = ["notify", "start_automation", "post_webhook"] as const;
export type HookActionType = (typeof HOOK_ACTIONS)[number];

/** `HookAction` (serde tag `type`). */
export type HookAction =
  | { type: "notify"; title: string; body: string | null }
  | { type: "start_automation"; workflow_id: WorkflowId }
  | { type: "post_webhook"; url: string; secret_ref: string | null };

/** `HookSpec`. */
export interface HookSpec {
  name: string;
  company: CompanyId | null;
  event: OwnerEvent;
  action: HookAction;
  max_runs_per_hour: number | null;
}

export interface HookForm {
  name: string;
  company: string;
  event: OwnerEvent;
  action: HookActionType;
  title: string;
  target: string;
  url: string;
  secretRef: string;
  perHour: number;
}

export const DEFAULT_PER_HOUR = 6;
export const MAX_PER_HOUR = 60;

export const emptyHookForm = (): HookForm => ({ name: "", company: "", event: "task_done", action: "notify", title: "", target: "", url: "", secretRef: "", perHour: DEFAULT_PER_HOUR });

/** Same rule as the backend: https anywhere, http only to this computer, no credentials in the URL. */
export function webhookUrlOk(raw: string): boolean {
  try {
    const u = new URL(raw.trim());
    if (u.username || u.password) return false;
    const host = u.hostname.replace(/^\[|\]$/g, "").toLowerCase();
    const loopback = host === "localhost" || host === "::1" || /^127(\.\d{1,3}){3}$/.test(host);
    return u.protocol === "https:" || (u.protocol === "http:" && loopback);
  } catch {
    return false;
  }
}

/** i18n keys (namespace `automationHooks`) of what the form still needs; empty when it can be sent. */
export function hookProblems(f: HookForm): string[] {
  const out: string[] = [];
  if (!f.name.trim()) out.push("needName");
  if (f.action === "notify" && !f.title.trim()) out.push("needTitle");
  if (f.action === "start_automation" && !f.target) out.push("needTarget");
  if (f.action === "post_webhook" && !webhookUrlOk(f.url)) out.push("needUrl");
  if (f.action === "post_webhook" && f.secretRef.trim() && !f.secretRef.trim().startsWith("automation.")) out.push("needSecretPrefix");
  if (!Number.isInteger(f.perHour) || f.perHour < 1 || f.perHour > MAX_PER_HOUR) out.push("needPerHour");
  return out;
}

export function toHookSpec(f: HookForm): HookSpec {
  const action: HookAction =
    f.action === "notify"
      ? { type: "notify", title: f.title.trim(), body: null }
      : f.action === "start_automation"
        ? { type: "start_automation", workflow_id: f.target }
        : { type: "post_webhook", url: f.url.trim(), secret_ref: f.secretRef.trim() || null };
  return { name: f.name.trim(), company: f.company || null, event: f.event, action, max_runs_per_hour: f.perHour };
}
