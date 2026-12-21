/**
 * Talking to the app and hearing it (aai-voice; src-tauri commands/voice.rs). The app opens
 * the microphone itself, between `start` and its end; the words come back as
 * text and are sent with the ordinary chat commands. Reading out
 * gets text the screen already shows. Same mirroring rules as `api.ts`.
 */
import { call, type EmployeeId } from "./api";
import type { Attachment, AttachmentRefusal, MessageAttachment } from "./api-attachments";

export type VoicePackId = "hearing" | "speaking";
/** Counts up from 1 in this run of the app. */
export type ListenId = number;
export type SpeakId = number;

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
  | "engine_failed"
  | "no_loudspeaker"
  | "no_voice_for_language";

/** An expected refusal is an answer. Serde `tag = "outcome"`. */
export type VoiceAnswer<T> = { outcome: "done"; value: T } | { outcome: "refused"; problem: VoiceProblem };

export interface Listened {
  heard: { result: "text"; text: string } | { result: "nothing" };
  seconds: number;
}

/** A voice message that was just recorded. */
export interface RecordedVoice extends Listened {
  /** Kept until the message is sent. */
  recording: Attachment | null;
  refusal: AttachmentRefusal | null;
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
  speaking: SpeakId | null;
}

export interface VoiceSettings {
  check_before_sending: boolean;
  /** Read new answers aloud. */
  speak_answers: boolean;
  /** "natural:F1" or "windows:<id>"; null: not chosen yet. */
  voice: string | null;
  /** Percent of the voice's own speed, 50 to 200. */
  speed: number;
  /** Worn: hands-free listens while an answer is read, so speaking interrupts it. */
  headphones: boolean;
}

export interface Voices {
  /** F1 to F5 are women's voices, M1 to M5 men's. */
  natural: string[];
  windows: { id: string; name: string; language: string; female: boolean }[];
}

/** The last two: hands-free only. */
export type EndReason = "too_long" | "microphone_lost" | "stopped" | "quiet" | "failed";
/** Hands-free: for the owner to speak, speaking, or their words are being written down. */
export type TurnState = "waiting" | "speaking" | "writing";

/** src-tauri events.rs VOICE. Serde `tag = "kind"`. */
export type VoiceEvent =
  | { kind: "level"; id: ListenId; level: number }
  | { kind: "ended"; id: ListenId; reason: EndReason }
  | { kind: "turn"; id: ListenId; state: TurnState }
  | { kind: "pack"; status: VoicePack }
  | ({ kind: "speaking"; id: SpeakId } & ({ state: "preparing" | "speaking" } | { state: "ended"; problem: VoiceProblem | null }));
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
  finishMessage: (id: ListenId) => call<VoiceAnswer<RecordedVoice>>("voice_message_finish", { id }),
  attachMessage: (messageId: string, recordingId: string) => call<void>("voice_message_attach", { messageId, recordingId }),
  messages: (employeeId: EmployeeId) => call<MessageAttachment[]>("voice_messages", { employeeId }),
  /** Only the recording; the message stays. */
  removeRecording: (id: string) => call<void>("voice_message_remove", { id }),
  playMessage: (id: string, fromMs: number) => call<VoiceAnswer<SpeakId>>("voice_message_play", { id, fromMs }),
  handsFreeStart: () => call<VoiceAnswer<ListenId>>("voice_hands_free_start"),
  /** Answers at the end of the owner's next turn; refused with "not_listening" once it has ended. */
  handsFreeNext: (id: ListenId) => call<VoiceAnswer<string>>("voice_hands_free_next", { id }),
  /** Without an id: whatever is open. */
  cancel: (id: ListenId | null) => call<void>("voice_listen_cancel", { id }),
  voices: () => call<Voices>("voice_voices"),
  /** `language`: the one the app is shown in. */
  speakStart: (language: string) => call<VoiceAnswer<SpeakId>>("voice_speak_start", { language }),
  /** False: this is no longer being read out. */
  speakAdd: (id: SpeakId, text: string) => call<boolean>("voice_speak_add", { id, text }),
  speakEnd: (id: SpeakId) => call<void>("voice_speak_end", { id }),
  /** Without an id: whatever is being said. */
  speakStop: (id: SpeakId | null) => call<void>("voice_speak_stop", { id }),
  openMicrophoneSettings: () => call<void>("voice_open_microphone_settings"),
};
