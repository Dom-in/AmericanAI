/**
 * Discord presence and automatic update checks: chosen in Settings, kept in the
 * backend: Discord in its own presence settings (aai-presence, the single source
 * for whether anything is shared), the update check in the app preferences.
 *
 * Builds before 0.1.1 kept the choice only in this window's local storage; that
 * copy is read once, moved to the backend and removed (`migrateLocalExtras`).
 */
import type { Preferences } from "@/lib/api";
import type { PresenceSettings } from "@/features/discord-presence/types";
import { clearSavedFirstRunExtras, savedFirstRunExtras } from "./gate";
import type { Extras } from "./types";

/** What saving and reading the extras needs from the backend (tests pass fakes). */
export interface ExtrasBackend {
  getPreferences: () => Promise<Preferences>;
  setPreferences: (p: Preferences) => Promise<Preferences>;
  getPresence: () => Promise<PresenceSettings>;
  setPresence: (s: PresenceSettings) => Promise<void>;
}

/** Store the choice. Presence keeps its other settings; only `enabled` changes. */
export async function saveExtras(backend: ExtrasBackend, extras: Extras): Promise<void> {
  const [prefs, presence] = await Promise.all([backend.getPreferences(), backend.getPresence()]);
  if (prefs.auto_check_updates !== extras.autoCheckUpdates) {
    await backend.setPreferences({ ...prefs, auto_check_updates: extras.autoCheckUpdates });
  }
  if (presence.enabled !== extras.discordPresence) {
    await backend.setPresence({ ...presence, enabled: extras.discordPresence });
  }
}

/**
 * A new install shares nothing until the owner says so: the presence setting
 * ships switched on, and the guided start no longer asks about it. Settings
 * turns it on.
 */
export async function presenceOffForNewInstall(backend: Pick<ExtrasBackend, "getPresence" | "setPresence">): Promise<void> {
  const presence = await backend.getPresence();
  if (presence.enabled) await backend.setPresence({ ...presence, enabled: false });
}

/** The stored choice, or null when the update check was never chosen. */
export async function loadExtras(backend: ExtrasBackend): Promise<Extras | null> {
  const [prefs, presence] = await Promise.all([backend.getPreferences(), backend.getPresence()]);
  if (prefs.auto_check_updates === null || prefs.auto_check_updates === undefined) return null;
  return { autoCheckUpdates: prefs.auto_check_updates, discordPresence: presence.enabled };
}

/**
 * Move a choice saved by an older build from local storage to the backend,
 * unless the backend already has one. Returns whether anything was moved.
 */
export async function migrateLocalExtras(backend: ExtrasBackend): Promise<boolean> {
  const local = savedFirstRunExtras();
  if (!local) return false;
  if ((await loadExtras(backend)) === null) await saveExtras(backend, local);
  clearSavedFirstRunExtras();
  return true;
}
