/**
 * Discord Rich Presence (crates/aai-presence; src-tauri commands/presence.rs).
 * Same mirroring rules as `api.ts`. Presence can always be turned off: saving
 * `enabled: false` clears it on Discord at once.
 */
import type { Activity, DiscordPresenceApi, PresenceSettings, PresenceStatus } from "@/features/discord-presence/types";
import { call } from "./api";

export const presenceApi: DiscordPresenceApi = {
  getSettings: () => call<PresenceSettings>("presence_settings_get"),
  saveSettings: async (settings) => {
    await call<PresenceSettings>("presence_settings_set", { settings });
  },
  status: () => call<PresenceStatus>("presence_status"),
  preview: (settings) => call<Activity | null>("presence_preview", { settings }),
};
