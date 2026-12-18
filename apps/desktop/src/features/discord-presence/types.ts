/**
 * Discord Rich Presence settings. The shapes mirror crates/aai-presence
 * (serde names): PresenceSettings, PresenceStatus and Activity.
 */

/** How much the presence says. */
export type DetailLevel = "basic" | "detailed";

export interface PresenceSettings {
  /** Show a presence on Discord at all. */
  enabled: boolean;
  detail: DetailLevel;
  /** "01:23:45 elapsed" from when AmericanAI started. */
  show_elapsed_time: boolean;
  /** The "Try AmericanAI" button. */
  show_button: boolean;
}

/** The connection, as aai_presence::PresenceStatus serialises it. */
export type PresenceStatus =
  | { state: "off" }
  | { state: "connecting" }
  | { state: "connected" }
  | { state: "not_running" }
  | { state: "refused"; message: string };

/** What Discord is sent (aai_presence::Activity). */
export interface Activity {
  /** 0 = "Playing". */
  type: number;
  details?: string;
  state?: string;
  /** Unix seconds. */
  timestamps?: { start: number };
  assets: {
    large_image: string;
    large_text: string;
    small_image?: string;
    small_text?: string;
  };
  buttons?: { label: string; url: string }[];
}

/**
 * Everything the section needs from the backend. It never calls Tauri itself;
 * see WIRING.md in crates/aai-presence for the commands behind each method.
 */
export interface DiscordPresenceApi {
  getSettings(): Promise<PresenceSettings>;
  /** Saves and applies at once (clearing the presence when turned off). */
  saveSettings(settings: PresenceSettings): Promise<void>;
  status(): Promise<PresenceStatus>;
  /** What Discord would show with these settings right now; null = nothing. */
  preview(settings: PresenceSettings): Promise<Activity | null>;
}
