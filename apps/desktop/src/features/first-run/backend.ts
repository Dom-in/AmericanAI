/** The real backend behind the first-run extras (see extras.ts). */
import { api, hasBackend } from "@/lib/api";
import { presenceApi } from "@/lib/api-presence";
import { migrateLocalExtras, type ExtrasBackend } from "./extras";

/** App preferences (update check) and Discord presence settings. */
export const extrasBackend: ExtrasBackend = {
  getPreferences: api.settingsGet,
  setPreferences: api.settingsSet,
  getPresence: presenceApi.getSettings,
  setPresence: presenceApi.saveSettings,
};

/**
 * Once per launch: move extras an older build kept in local storage to the
 * backend. A failure leaves the local copy for the next launch and is logged.
 */
export function migrateFirstRunExtras(): void {
  if (!hasBackend()) return;
  migrateLocalExtras(extrasBackend).catch((e: unknown) => {
    console.warn("first-run choices could not be moved to the backend; retrying next launch", e);
  });
}
