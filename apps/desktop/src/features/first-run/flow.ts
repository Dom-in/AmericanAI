/** The guided start's rules: steps, what is remembered, what is offered. Pure apart from local storage. */
import type { LocalProbe, ProviderDescriptor } from "@/lib/api";
import type { StartAi, StartModel } from "@/lib/api-simple-start";
import type { ChatGptPlanAccount } from "@/lib/api-chatgpt";
import type { VendorSignInView } from "@/lib/api-vendor-sign-in";
import type { Chosen, Progress, Step } from "./types";

export const STEPS: readonly Step[] = ["connect", "goal", "hire"];
export const EMPTY_PROGRESS: Progress = { step: "connect", pick: null, later: false, goal: "", name: null, title: null, company: null };

/** Ways to connect shown before "More ways to connect". */
export const SHOWN_CHOICES = 3;

/** Examples on the goal step; each has a job title of its own. */
export const EXAMPLES = ["emails", "posts", "plan", "text"] as const;
export type Example = (typeof EXAMPLES)[number];

const PROGRESS_KEY = "aai.first-run.progress";

function store(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

const textOrNull = (v: unknown) => (typeof v === "string" ? v : null);

/** Where the owner left off. Never holds a key. */
export function loadProgress(): Progress {
  try {
    const v = JSON.parse(store()?.getItem(PROGRESS_KEY) ?? "null") as Partial<Progress> | null;
    if (!v || !STEPS.includes(v.step as Step)) return EMPTY_PROGRESS;
    const pick = v.pick && typeof v.pick.accountId === "string" && typeof v.pick.modelId === "string" ? { accountId: v.pick.accountId, modelId: v.pick.modelId } : null;
    const later = !pick && v.later === true;
    // Without a chosen AI, or the choice to go on without one, only the first step makes sense.
    return { step: pick || later ? (v.step as Step) : "connect", pick, later, goal: textOrNull(v.goal) ?? "", name: textOrNull(v.name), title: textOrNull(v.title), company: textOrNull(v.company) };
  } catch {
    return EMPTY_PROGRESS;
  }
}

/** Whether the setup was opened before on this computer. */
export function hasProgress(): boolean {
  return (store()?.getItem(PROGRESS_KEY) ?? null) !== null;
}

export function saveProgress(p: Progress): void {
  try {
    store()?.setItem(PROGRESS_KEY, JSON.stringify(p));
  } catch {
    // Storage blocked: closing the app starts the setup over, which is harmless.
  }
}

export function clearProgress(): void {
  try {
    store()?.removeItem(PROGRESS_KEY);
  } catch {
    // Storage blocked: nothing was saved there either.
  }
}

/** An AI an employee can answer with: a connected model, or the owner's own account in a vendor's app. */
export interface StartOption extends Omit<StartModel, "cost"> {
  cost: StartModel["cost"] | "plan";
  ai: StartAi;
  /** The owner's ChatGPT account, whose plan employees may not use yet: "Start" asks for that. */
  asks_plan?: boolean;
}

export const modelOption = (m: StartModel): StartOption => ({ ...m, ai: { kind: "model", account_id: m.account_id, model_id: m.model_id } });

/**
 * The owner's own account as an option, once the app is added and signed in
 * with it. An API key inside that app charges per use, so it does not count.
 */
export function accountOption(v: VendorSignInView | undefined, accountLabel: string): StartOption | null {
  if (!v?.in_use || v.running || v.account?.state !== "signed_in") return null;
  if (v.account.billing !== "plan" && v.account.billing !== "not_reported") return null;
  return { account_id: `agent:${v.agent_id}`, account_name: accountLabel, provider: v.agent_id, provider_name: v.app, model_id: v.agent_id, display_name: v.account_name, cost: "plan", ai: { kind: "agent", agent_id: v.agent_id } };
}

/**
 * The connected models, with those of the owner's ChatGPT accounts named for
 * what they are: paid by a plan, not by use. Only the account in use stays.
 */
export function withPlans(models: readonly StartModel[], plans: readonly ChatGptPlanAccount[]): StartOption[] {
  return models.flatMap((m) => {
    const plan = plans.find((p) => p.account_id === m.account_id);
    if (!plan) return [modelOption(m)];
    return plan.active ? [{ ...modelOption(m), cost: "plan" as const, asks_plan: !plan.background_use }] : [];
  });
}

/** The ChatGPT plan as a way to connect, once it works here. */
export function planOption(models: readonly StartOption[], plans: readonly ChatGptPlanAccount[]): StartOption | null {
  const plan = plans.find((p) => p.active && p.state === "ready");
  return models.find((m) => m.account_id === plan?.account_id) ?? null;
}

/** The best model of each connected account, real AIs only, in the backend's order. */
export function readyChoices(models: readonly StartOption[]): StartOption[] {
  const seen = new Set<string>();
  return models.filter((m) => m.cost !== "test_only" && m.cost !== "plan" && !seen.has(m.account_id) && seen.add(m.account_id));
}

/** Servers answering on this computer that are not connected yet. */
export function localChoices(probes: readonly LocalProbe[]): LocalProbe[] {
  return probes.filter((p) => p.reachable && p.models.length > 0 && p.existing_account_ids.length === 0);
}

/** Running here, but with nothing downloaded to answer with. */
export function emptyServers(probes: readonly LocalProbe[]): LocalProbe[] {
  return probes.filter((p) => p.reachable && p.models.length === 0);
}

/** Services that need only a key: no address to type, nothing on this computer. */
export function keyServices(catalog: readonly ProviderDescriptor[]): ProviderDescriptor[] {
  return catalog.filter((d) => d.requires_api_key && !d.local && d.protocol !== "mock" && d.kind !== "custom" && d.default_base_url !== null && !d.default_base_url.includes("{")).sort((a, b) => a.name.localeCompare(b.name));
}

/** The service a key is for, when its documented start says so (docs/integrations/providers). */
export function serviceOfKey(key: string): string | null {
  const k = key.trim();
  if (k.startsWith("sk-or-v1-")) return "open_router";
  if (k.startsWith("sk-ant-")) return "anthropic";
  return null;
}

export function findPick(models: readonly StartOption[], pick: Chosen | null): StartOption | null {
  return models.find((m) => m.account_id === pick?.accountId && m.model_id === pick.modelId) ?? null;
}

/** Which example the goal started from, so the job title fits it. Anything else is "other". */
export function exampleOf(goal: string, textFor: (e: Example) => string): Example | "other" {
  const g = goal.trim().toLowerCase();
  return EXAMPLES.find((e) => g.startsWith(textFor(e).toLowerCase())) ?? "other";
}
