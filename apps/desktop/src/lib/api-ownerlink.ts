/**
 * The owner's phone link over Telegram (aai-ownerlink model.rs, store/mod.rs;
 * src-tauri commands/ownerlink.rs). Desk-only commands; the bot token is
 * sent once to `setup` and kept only in the OS credential store.
 * Same mirroring rules as `api.ts`.
 */
import { call } from "./api";

/** `IntegrationStatus`. */
export type LinkStatus = "not_set_up" | "paired" | "paused" | "error";

/** `StatusView`: never a credential or a raw chat id. */
export interface PhoneLinkStatus {
  channel: "telegram" | "phone_app";
  name: string;
  description: string;
  status: LinkStatus;
  status_label: string;
  enabled: boolean;
  paired: boolean;
  paused: boolean;
  pairing_active: boolean;
  pairing_expires_at: string | null;
  /** Set when the last pairing code was burnt by too many wrong codes. */
  pairing_burnt_at: string | null;
  paired_at: string | null;
  /** 12 hex characters of the salted sender digest. */
  sender_fingerprint: string | null;
  last_error: string | null;
  queued_messages: number;
}

/** `PairingCode`: shown once, valid until `expires_at`. */
export interface PairingCode {
  code: string;
  expires_at: string;
}

/** `StoredEvent`, newest first. */
export interface PhoneLinkEvent {
  kind: string;
  sender_hash: string | null;
  approval_id: string | null;
  detail: string;
  at: string;
}

export const phoneLinkApi = {
  status: () => call<PhoneLinkStatus>("ownerlink_status"),
  setup: (token: string) => call<PhoneLinkStatus>("ownerlink_setup", { token }),
  pair: () => call<PairingCode>("ownerlink_pair"),
  cancelPairing: () => call<PhoneLinkStatus>("ownerlink_cancel_pairing"),
  unpair: () => call<PhoneLinkStatus>("ownerlink_unpair"),
  pause: () => call<PhoneLinkStatus>("ownerlink_pause"),
  resume: () => call<PhoneLinkStatus>("ownerlink_resume"),
  test: () => call<PhoneLinkStatus>("ownerlink_test"),
  disable: (confirmed: boolean) => call<PhoneLinkStatus>("ownerlink_disable", { confirmed }),
  events: (limit: number) => call<PhoneLinkEvent[]>("ownerlink_events", { limit }),
};
export type PhoneLinkApi = typeof phoneLinkApi;
