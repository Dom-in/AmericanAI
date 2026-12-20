import type { HelperApp } from "@/lib/api-helper-apps";

/** "Later" per app: the version it was said for. A newer one is mentioned again. */
export type Later = Readonly<Record<string, string>>;
const LATER_KEY = "americanai.helperUpdatesLater";

/** The first app whose update the owner has to do something about and has not put off. */
export function bannerApp(apps: readonly HelperApp[], later: Later): HelperApp | null {
  return apps.find((a) => a.update.state === "available" && a.installed?.update_route !== "itself" && a.job?.state !== "running" && a.job?.state !== "checking" && later[a.id] !== a.update.to) ?? null;
}

export function readLater(): Later {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(LATER_KEY) ?? "{}");
    return saved && typeof saved === "object" ? (saved as Later) : {};
  } catch {
    return {}; // Storage blocked or damaged: the notice is simply shown again.
  }
}

export function saveLater(later: Later, app: HelperApp): Later {
  if (app.update.state !== "available") return later;
  const next = { ...later, [app.id]: app.update.to };
  try {
    localStorage.setItem(LATER_KEY, JSON.stringify(next));
  } catch {
    // Storage full or blocked: "Later" lasts for this session only.
  }
  return next;
}
