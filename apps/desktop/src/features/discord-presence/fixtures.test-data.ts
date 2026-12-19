/** Test data. Never imported by the section itself. */
import type { Activity, DiscordPresenceApi, PresenceSettings } from "./types";

export const START = 1_766_000_000;
/** 1 h 2 min 3 s after START. */
export const NOW_MS = (START + 3723) * 1000;

export const SETTINGS: PresenceSettings = { enabled: true, detail: "basic", show_elapsed_time: true, show_button: true };

export const BASIC: Activity = {
  type: 0,
  details: "Running an AI company",
  state: "3 employees working",
  timestamps: { start: START },
  assets: { large_image: "americanai_logo", large_text: "AmericanAI", small_image: "working", small_text: "3 employees working" },
  buttons: [{ label: "Try AmericanAI", url: "https://github.com/Dom-in/AmericanAI" }],
};

export const DETAILED: Activity = {
  ...BASIC,
  details: "Running Acme Robotics",
  state: "Fixing CI on AmericasM",
};

export const IDLE: Activity = {
  type: 0,
  details: "Running an AI company",
  state: "Idle",
  assets: { large_image: "americanai_logo", large_text: "AmericanAI", small_image: "idle", small_text: "Idle" },
};

/** An adapter that never answers: the section stays on its skeleton. */
export const pendingApi: DiscordPresenceApi = {
  getSettings: () => new Promise(() => {}),
  saveSettings: () => new Promise(() => {}),
  status: () => new Promise(() => {}),
  preview: () => new Promise(() => {}),
};
