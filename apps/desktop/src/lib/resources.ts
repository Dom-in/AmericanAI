/** AI Resources: wording and pure helpers for the resources screen and its fallback editor. */
import type { Tone } from "@/components/ui";
import type { AccessKind, AccountResource, FallbackEntry, LimitBar, PreviewStep } from "./api-resources";

export const ACCESS_COPY: Record<AccessKind, { label: string; note: string }> = {
  api_key: {
    label: "API key",
    note: "Pay-per-use API access: the provider bills every request to the plan behind this key. Not a subscription sign-in.",
  },
  subscription: {
    label: "ChatGPT plan",
    note: "Your own ChatGPT plan, connected with OpenAI's sign-in. Usage counts against that plan, not against an API key.",
  },
  open_endpoint: {
    label: "Open endpoint",
    note: "An endpoint used without a key. Whether it charges is up to whoever runs it.",
  },
  local_server: {
    label: "Local server",
    note: "Runs on this computer's own hardware; the provider records no per-request charge.",
  },
  demo: {
    label: "Offline demo",
    note: "The built-in demo provider. It answers with canned text and never contacts anyone.",
  },
};

export const LIMIT_SOURCE_LABEL: Record<LimitBar["source"], string> = {
  configured_monthly_budget: "Monthly budget you set",
};

/** Remaining share of a limit, 0..1. */
export function remainingShare(bar: Pick<LimitBar, "limit_usd" | "used_usd">): number {
  if (!(bar.limit_usd > 0)) return 0;
  return Math.min(1, Math.max(0, (bar.limit_usd - bar.used_usd) / bar.limit_usd));
}

/** Colour by remaining share (ok at 30% or more, warn below, danger below 10%); always shown with the numbers. */
export function limitTone(bar: Pick<LimitBar, "limit_usd" | "used_usd">): Tone {
  const left = remainingShare(bar);
  if (left < 0.1) return "danger";
  if (left < 0.3) return "warn";
  return "ok";
}

/** Whether spend is ahead of an even pace through the window. */
export function aheadOfPace(bar: Pick<LimitBar, "limit_usd" | "used_usd" | "window_elapsed">): boolean {
  return bar.limit_usd > 0 && bar.used_usd / bar.limit_usd > bar.window_elapsed;
}

export function entryKey(e: FallbackEntry): string {
  return `${e.account_id}:${e.model_id ?? "*"}`;
}

export function sameOrder(a: readonly FallbackEntry[], b: readonly FallbackEntry[]): boolean {
  return a.length === b.length && a.every((e, i) => entryKey(e) === entryKey(b[i]!));
}

/** Move the item at `from` to `to` (both clamped), returning a new list. */
export function moveItem<T>(list: readonly T[], from: number, to: number): T[] {
  if (from < 0 || from >= list.length) return [...list];
  const target = Math.max(0, Math.min(list.length - 1, to));
  const next = [...list];
  const [item] = next.splice(from, 1);
  next.splice(target, 0, item as T);
  return next;
}

/** Entries that are not yet in the order and could be added: each account "any model", then each listed model. */
export function addableEntries(accounts: readonly AccountResource[], order: readonly FallbackEntry[]): FallbackEntry[] {
  const used = new Set(order.map(entryKey));
  const out: FallbackEntry[] = [];
  for (const a of accounts) {
    const any: FallbackEntry = { account_id: a.account.id, model_id: null };
    if (!used.has(entryKey(any))) out.push(any);
    for (const m of a.models) {
      if (!m.available) continue;
      const e: FallbackEntry = { account_id: a.account.id, model_id: m.model_id };
      if (!used.has(entryKey(e))) out.push(e);
    }
  }
  return out;
}

export function entryLabel(e: FallbackEntry, accounts: readonly AccountResource[]): string {
  const a = accounts.find((x) => x.account.id === e.account_id);
  const name = a?.account.display_name ?? "A removed account";
  return e.model_id ? `${name}: ${e.model_id}` : `${name}: any model`;
}

/** The router's behaviour under an order, in words. */
export function describeOrder(order: readonly FallbackEntry[], accounts: readonly AccountResource[]): string {
  if (order.length === 0) {
    return "No order is set: each request goes to the model the router ranks best for the task (capabilities, cost, health and measured results), skipping accounts that are cooling down, disabled or over their monthly budget.";
  }
  const first = entryLabel(order[0]!, accounts);
  const rest = order.length > 1 ? ` If it cannot take the work (cooling down, over budget, missing a capability, or failing), the next entry is tried, down the list.` : "";
  return `Employees without their own model policy start on ${first}.${rest} Models not listed are tried after the list, in the router's ranking. An employee's own fallback order replaces this one.`;
}

/** "1st choice", "added by the router" and so on, for a preview step. */
export function stepNote(step: Pick<PreviewStep, "listed_position">): string {
  return step.listed_position === null ? "not listed, ranked by the router" : `entry ${step.listed_position + 1} in the list`;
}
