/** AI Resources: wording and pure helpers for the resources screen and its fallback editor. */
import type { Tone } from "@/components/ui";
import { t, tr } from "@/lib/i18n";
import type { AccessKind, AccountResource, FallbackEntry, LimitBar, PreviewStep } from "./api-resources";

const ACCESS_KINDS: AccessKind[] = ["api_key", "subscription", "open_endpoint", "local_server", "paired_computer", "demo"];

/** Read when shown, so the text follows the chosen language. */
export const ACCESS_COPY = Object.fromEntries(
  ACCESS_KINDS.map((kind) => [
    kind,
    {
      get label() {
        return tr(`resources.access.${kind}.label`, kind);
      },
      get note() {
        return tr(`resources.access.${kind}.note`, "");
      },
    },
  ]),
) as Record<AccessKind, { readonly label: string; readonly note: string }>;

export const limitSourceLabel = (source: LimitBar["source"]): string => tr(`resources.limitSource.${source}`, source);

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
  const name = a?.account.display_name ?? t("resources.removedAccount");
  return e.model_id ? `${name}: ${e.model_id}` : t("resources.entryAny", { account: name });
}

/** What the app does under an order, in words. */
export function describeOrder(order: readonly FallbackEntry[], accounts: readonly AccountResource[]): string {
  if (order.length === 0) return t("resources.orderNone");
  const parts = [t("resources.orderFirst", { first: entryLabel(order[0]!, accounts) })];
  if (order.length > 1) parts.push(t("resources.orderNext"));
  parts.push(t("resources.orderRest"));
  return parts.join(" ");
}

/** Where a preview step came from: its place in the list, or chosen by the app. */
export function stepNote(step: Pick<PreviewStep, "listed_position">): string {
  return step.listed_position === null ? t("resources.stepNotListed") : t("resources.stepListed", { n: step.listed_position + 1 });
}
