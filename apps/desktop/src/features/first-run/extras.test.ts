import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Preferences } from "@/lib/api";
import type { PresenceSettings } from "@/features/discord-presence/types";
import { loadExtras, migrateLocalExtras, saveExtras, type ExtrasBackend } from "./extras";
import { savedFirstRunExtras } from "./gate";

const EXTRAS_KEY = "aai.first-run.extras";

// vitest runs in node, without a DOM: a minimal Storage for gate.ts.
const memory = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => memory.get(k) ?? null,
  setItem: (k: string, v: string) => void memory.set(k, v),
  removeItem: (k: string) => void memory.delete(k),
  clear: () => memory.clear(),
});

function fakeBackend(prefs: Partial<Preferences> = {}, presence: Partial<PresenceSettings> = {}) {
  const state = {
    prefs: { theme: "dark", accent: "cobalt", pinned: ["models"], nav_collapsed: false, show_all_features: false, auto_check_updates: null, last_seen_version: null, ...prefs } as Preferences,
    presence: { enabled: true, detail: "detailed", show_elapsed_time: false, show_button: true, ...presence } as PresenceSettings,
  };
  const backend: ExtrasBackend = {
    getPreferences: vi.fn(async () => state.prefs),
    setPreferences: vi.fn(async (p: Preferences) => (state.prefs = p)),
    getPresence: vi.fn(async () => state.presence),
    setPresence: vi.fn(async (s: PresenceSettings) => {
      state.presence = s;
    }),
  };
  return { state, backend };
}

describe("first-run extras in the backend", () => {
  beforeEach(() => localStorage.clear());

  it("saves the update choice in preferences and presence in its own settings, keeping the rest", async () => {
    const { state, backend } = fakeBackend();
    await saveExtras(backend, { discordPresence: false, autoCheckUpdates: true });
    expect(state.prefs).toMatchObject({ auto_check_updates: true, pinned: ["models"] });
    expect(state.presence).toEqual({ enabled: false, detail: "detailed", show_elapsed_time: false, show_button: true });
    expect(await loadExtras(backend)).toEqual({ discordPresence: false, autoCheckUpdates: true });
  });

  it("writes nothing that is already stored", async () => {
    const { backend } = fakeBackend({ auto_check_updates: false }, { enabled: true });
    await saveExtras(backend, { discordPresence: true, autoCheckUpdates: false });
    expect(backend.setPreferences).not.toHaveBeenCalled();
    expect(backend.setPresence).not.toHaveBeenCalled();
  });

  it("reads as never chosen until the update choice is stored", async () => {
    expect(await loadExtras(fakeBackend().backend)).toBeNull();
  });

  it("moves an older build's local choice to the backend once and removes it", async () => {
    localStorage.setItem(EXTRAS_KEY, JSON.stringify({ discordPresence: false, autoCheckUpdates: false }));
    const { state, backend } = fakeBackend();
    expect(await migrateLocalExtras(backend)).toBe(true);
    expect(state.prefs.auto_check_updates).toBe(false);
    expect(state.presence.enabled).toBe(false);
    expect(localStorage.getItem(EXTRAS_KEY)).toBeNull();
    expect(await migrateLocalExtras(backend)).toBe(false);
  });

  it("never overwrites a choice the backend already has", async () => {
    localStorage.setItem(EXTRAS_KEY, JSON.stringify({ discordPresence: false, autoCheckUpdates: false }));
    const { state, backend } = fakeBackend({ auto_check_updates: true }, { enabled: true });
    await migrateLocalExtras(backend);
    expect(state.prefs.auto_check_updates).toBe(true);
    expect(state.presence.enabled).toBe(true);
    expect(localStorage.getItem(EXTRAS_KEY)).toBeNull();
  });

  it("ignores a malformed local copy", () => {
    localStorage.setItem(EXTRAS_KEY, JSON.stringify({ discordPresence: "yes" }));
    expect(savedFirstRunExtras()).toBeNull();
  });
});
