import type { HelperApp, HelperAppId, HelperJob } from "@/lib/api-helper-apps";

export const isRunning = (job: HelperJob | null | undefined): job is HelperJob => job?.state === "running" || job?.state === "checking" || job?.state === "finishing";

/** "Later" per app: the version it was said for. A newer one is mentioned again. */
export type Later = Readonly<Record<string, string>>;
const LATER_KEY = "americanai.helperUpdatesLater";

/** The apps whose update the owner has to do something about and has not put off. */
export function bannerApps(apps: readonly HelperApp[], later: Later): HelperApp[] {
  return apps.filter((a) => a.update.state === "available" && a.installed?.update_route !== "itself" && !isRunning(a.job) && later[a.id] !== a.update.to);
}

export function readLater(): Later {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(LATER_KEY) ?? "{}");
    return saved && typeof saved === "object" ? (saved as Later) : {};
  } catch {
    return {}; // Storage blocked or damaged: the notice is simply shown again.
  }
}

export function saveLater(later: Later, apps: readonly HelperApp[]): Later {
  const next: Record<string, string> = { ...later };
  for (const a of apps) if (a.update.state === "available") next[a.id] = a.update.to;
  try {
    localStorage.setItem(LATER_KEY, JSON.stringify(next));
  } catch {
    // Storage full or blocked: "Later" lasts for this session only.
  }
  return next;
}

/** What "Update all" can do now: every app with an Update button. */
export const updatable = (apps: readonly HelperApp[]): HelperApp[] => apps.filter((a) => a.offer?.action === "update");

/** Where "Update all" is: the apps still waiting, and what kept one from starting. The results themselves are the apps' jobs. */
export interface UpdateAllState {
  active: boolean;
  waiting: readonly HelperAppId[];
  errors: Readonly<Partial<Record<HelperAppId, unknown>>>;
}

/**
 * Updates the apps one after another. A failed one, or "no" to Windows' question for one, does not
 * stop the others. Stop (and the emergency stop) does: such a job is cancelled without a reason.
 */
export async function updateAll(apps: readonly HelperApp[], run: (app: HelperApp) => Promise<HelperJob>, onChange: (state: UpdateAllState) => void): Promise<void> {
  const errors: Partial<Record<HelperAppId, unknown>> = {};
  for (const [i, app] of apps.entries()) {
    onChange({ active: true, waiting: apps.slice(i + 1).map((a) => a.id), errors: { ...errors } });
    try {
      const ended = await run(app);
      if (ended.state === "cancelled" && ended.failure === null) break;
    } catch (e) {
      errors[app.id] = e;
    }
  }
  onChange({ active: false, waiting: [], errors });
}
