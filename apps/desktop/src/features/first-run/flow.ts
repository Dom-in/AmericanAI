/** The guided start's rules: steps, what is remembered, what is offered. Pure apart from local storage. */
import type { LocalProbe, ProviderDescriptor } from "@/lib/api";
import type { StartModel } from "@/lib/api-simple-start";
import type { Chosen, Progress, Step } from "./types";

export const STEPS: readonly Step[] = ["connect", "goal", "hire"];
export const EMPTY_PROGRESS: Progress = { step: "connect", pick: null, goal: "", name: null, title: null, company: null };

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
    // Without a chosen AI only the first step makes sense.
    return { step: pick ? (v.step as Step) : "connect", pick, goal: textOrNull(v.goal) ?? "", name: textOrNull(v.name), title: textOrNull(v.title), company: textOrNull(v.company) };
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

/** The best model of each connected account, real AIs only, in the backend's order. */
export function readyChoices(models: readonly StartModel[]): StartModel[] {
  const seen = new Set<string>();
  return models.filter((m) => m.cost !== "test_only" && !seen.has(m.account_id) && seen.add(m.account_id));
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

export function findPick(models: readonly StartModel[], pick: Chosen | null): StartModel | null {
  return models.find((m) => m.account_id === pick?.accountId && m.model_id === pick.modelId) ?? null;
}

/** Which example the goal started from, so the job title fits it. Anything else is "other". */
export function exampleOf(goal: string, textFor: (e: Example) => string): Example | "other" {
  const g = goal.trim().toLowerCase();
  return EXAMPLES.find((e) => g.startsWith(textFor(e).toLowerCase())) ?? "other";
}
