/**
 * The owner's Discord bot (aai-ownerlink discord/link.rs and store.rs;
 * src-tauri commands/discord_bot.rs). Desk-only commands; the bot token is
 * sent once to `setup` and kept only in the OS credential store.
 * Same mirroring rules as `api.ts`.
 */
import { call } from "./api";
import type { PairingCode, PhoneLinkEvent } from "./api-ownerlink";

/** `Bot`: what Discord said at set-up. */
export interface DiscordBot {
  application_id: string;
  bot_user_id: string;
  name: string;
  /** Anyone may add it to their server. */
  is_public: boolean;
}

/** `Person`. */
export interface DiscordPerson {
  user_id: string;
  label: string;
  /** Null until this account sent the pairing code. */
  paired_at: string | null;
}

/** `Channel`. */
export interface DiscordChannel {
  channel_id: string;
  guild_id: string;
  name: string;
  /** Answers are written into the channel, for everyone who can read it. */
  details: boolean;
}

/** `DiscordStatus`: never the token. */
export interface DiscordStatus {
  enabled: boolean;
  paused: boolean;
  online: boolean;
  last_error: string | null;
  bot: DiscordBot | null;
  invite_url: string | null;
  people: DiscordPerson[];
  channels: DiscordChannel[];
  pairing_active: boolean;
  pairing_expires_at: string | null;
  pairing_burnt_at: string | null;
  queued_messages: number;
  /** The one confirmed account that may approve or deny waiting actions in its direct messages. Null (the default): only in the app. */
  approver: string | null;
}

export const discordApi = {
  status: () => call<DiscordStatus>("discord_bot_status"),
  setup: (token: string) => call<DiscordStatus>("discord_bot_setup", { token }),
  addPerson: (userId: string, label: string) => call<DiscordStatus>("discord_bot_add_person", { userId, label }),
  removePerson: (userId: string) => call<DiscordStatus>("discord_bot_remove_person", { userId }),
  pair: () => call<PairingCode>("discord_bot_pair"),
  cancelPairing: () => call<DiscordStatus>("discord_bot_cancel_pairing"),
  addChannel: (channelId: string) => call<DiscordStatus>("discord_bot_add_channel", { channelId }),
  setDetails: (channelId: string, details: boolean) => call<DiscordStatus>("discord_bot_set_details", { channelId, details }),
  removeChannel: (channelId: string) => call<DiscordStatus>("discord_bot_remove_channel", { channelId }),
  /** Choose the account that may decide approvals, or null to turn it off. */
  setApprover: (userId: string | null) => call<DiscordStatus>("discord_bot_set_approver", { userId }),
  pause: () => call<DiscordStatus>("discord_bot_pause"),
  resume: () => call<DiscordStatus>("discord_bot_resume"),
  disable: (confirmed: boolean) => call<DiscordStatus>("discord_bot_disable", { confirmed }),
  events: (limit: number) => call<PhoneLinkEvent[]>("discord_bot_events", { limit }),
};
export type DiscordApi = typeof discordApi;
