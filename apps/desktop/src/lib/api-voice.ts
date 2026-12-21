/**
 * Talking to the app (aai-voice; src-tauri commands/voice.rs). The app opens
 * the microphone itself, between `start` and its end; the words come back as
 * text and are sent with the ordinary chat commands. Same mirroring rules as
 * `api.ts`.
 */
import { call } from "./api";

export type VoicePackId = "hearing";
/** Counts up from 1 in this run of the app. */
export type ListenId = number;

/** aai-voice `VoiceProblem`. */
export type VoiceProblem =
  | "not_installed"
  | "no_microphone"
  | "microphone_refused"
  | "microphone_busy"
  | "microphone_lost"
  | "already_listening"
  | "not_listening"
  | "stopped"
  | "engine_failed";

/** An expected refusal is an answer. Serde `tag = "outcome"`. */
export type VoiceAnswer<T> = { outcome: "done"; value: T } | { outcome: "refused"; problem: VoiceProblem };

export interface Listened {
  heard: { result: "text"; text: string } | { result: "nothing" };
  seconds: number;
}

export interface VoiceSource {
  name: string;
  author: string;
  licence: string;
  licence_url: string;
  page: string;
}

export type PackProblem = "no_network" | "not_available" | "wrong_file" | "not_saved" | "does_not_work";

export type VoicePack = {
  id: VoicePackId;
  problem: PackProblem | null;
  download_bytes: number;
  missing_bytes: number;
  sources: VoiceSource[];
} & ({ state: "missing" | "checking" | "ready" } | { state: "downloading"; done: number; total: number });

export interface VoiceStatus {
  packs: VoicePack[];
  listening: ListenId | null;
}

export interface VoiceSettings {
  check_before_sending: boolean;
}

export type EndReason = "too_long" | "microphone_lost" | "stopped";

/** src-tauri events.rs VOICE. Serde `tag = "kind"`. */
export type VoiceEvent = { kind: "level"; id: ListenId; level: number } | { kind: "ended"; id: ListenId; reason: EndReason } | { kind: "pack"; status: VoicePack };
export const VOICE_EVENT = "aai://voice";

export const voiceApi = {
  status: () => call<VoiceStatus>("voice_status"),
  settings: () => call<VoiceSettings>("voice_settings_get"),
  setSettings: (settings: VoiceSettings) => call<VoiceSettings>("voice_settings_set", { settings }),
  install: (pack: VoicePackId) => call<void>("voice_install", { pack }),
  cancelInstall: () => call<void>("voice_install_cancel"),
  remove: (pack: VoicePackId) => call<void>("voice_remove", { pack }),
  openPage: (pack: VoicePackId, source: number, page: "source" | "licence") => call<void>("voice_open_page", { pack, source, page }),
  start: () => call<VoiceAnswer<ListenId>>("voice_listen_start"),
  finish: (id: ListenId) => call<VoiceAnswer<Listened>>("voice_listen_finish", { id }),
  /** Without an id: whatever is open. */
  cancel: (id: ListenId | null) => call<void>("voice_listen_cancel", { id }),
  openMicrophoneSettings: () => call<void>("voice_open_microphone_settings"),
};
