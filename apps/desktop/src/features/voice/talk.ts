/**
 * One message being spoken, from the press to the words. No DOM and no React,
 * so every order of events can be tested (`talk.test.ts`).
 *
 * Hold and let go, or press once to start and once more to end: a press
 * shorter than `TAP_MS` keeps the microphone open until the next one.
 */
import type { Attachment } from "@/lib/api-attachments";
import type { EndReason, ListenId, Listened, RecordedVoice, VoiceAnswer, VoiceEvent, VoiceProblem } from "@/lib/api-voice";

export const TAP_MS = 350;
export const TALK_KEYS = "Ctrl+Space";
const METER_BARS = 24;

export type TalkProblem = VoiceProblem | "nothing_heard" | "failed" | "not_kept";

export interface TalkState {
  phase: "idle" | "opening" | "listening" | "writing";
  /** Open until the next press, instead of until the button is let go. */
  latched: boolean;
  /** A voice message: the sound is kept too. */
  recording: boolean;
  /** When listening began, in ms. */
  since: number;
  /** The last few loudness values, 0 to 1. */
  levels: readonly number[];
  problem: TalkProblem | null;
}

export interface TalkBackend {
  start: () => Promise<VoiceAnswer<ListenId>>;
  finish: (id: ListenId) => Promise<VoiceAnswer<Listened>>;
  finishMessage: (id: ListenId) => Promise<VoiceAnswer<RecordedVoice>>;
  cancel: (id: ListenId | null) => Promise<void>;
  removeRecording: (id: string) => Promise<void>;
}

/** What to do with the words. `send` is false when the owner did not end the recording themselves. */
export type OnWords = (text: string, how: { send: boolean; recording: Attachment | null }) => void;

const IDLE: TalkState = { phase: "idle", latched: false, recording: false, since: 0, levels: [], problem: null };

export class Talk {
  private state: TalkState = IDLE;
  private id: ListenId | null = null;
  private pressedAt = 0;
  /** Counts presses, so that an answer to an earlier one is not taken for this one's. */
  private turn = 0;
  /** What happened while the microphone was still opening. */
  private early: "let_go" | "let_go_unsent" | null = null;
  private listeners = new Set<() => void>();
  /** How many places show that the microphone is on. */
  private signs = 0;

  constructor(
    private readonly backend: TalkBackend,
    private readonly onWords: OnWords,
    private readonly now: () => number = Date.now,
  ) {}

  get = (): TalkState => this.state;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(next: Partial<TalkState>): void {
    this.state = { ...this.state, ...next };
    this.listeners.forEach((l) => l());
  }
  private end(problem: TalkProblem | null = null): void {
    this.turn += 1;
    this.id = null;
    this.early = null;
    this.state = { ...IDLE, problem };
    this.listeners.forEach((l) => l());
  }

  /**
   * The line that says the microphone is on is on the screen; call the answer when it goes.
   * The microphone is never on without it.
   */
  showSign = (): (() => void) => {
    this.signs += 1;
    return () => {
      this.signs -= 1;
      if (this.signs === 0 && this.state.phase !== "writing") this.cancel();
    };
  };

  /** The button or the keys went down. */
  press(): void {
    if (this.signs === 0) return;
    if (this.state.phase === "listening" && this.state.latched) return void this.finish(true);
    if (this.state.phase !== "idle") return;
    this.pressedAt = this.now();
    void this.open();
  }

  /** The button or the keys were let go. `send` is false when something else ended it, such as another window. */
  release(send = true): void {
    const { phase, latched } = this.state;
    if (latched || (phase !== "opening" && phase !== "listening")) return;
    if (send && this.now() - this.pressedAt < TAP_MS) return this.set({ latched: true });
    if (phase === "opening") this.early = send ? "let_go" : "let_go_unsent";
    else void this.finish(send);
  }

  /** Start or end with one press, for the keyboard and screen readers. */
  toggle(): void {
    if (this.signs === 0) return;
    if (this.state.phase === "idle") {
      this.press();
      this.set({ latched: true });
    } else if (this.state.phase === "listening") void this.finish(true);
  }

  /** Begin a voice message, or end it. */
  record(): void {
    if (this.signs === 0) return;
    if (this.state.phase === "idle") {
      this.press();
      this.set({ latched: true, recording: true });
    } else if (this.state.recording && this.state.phase === "listening") void this.finish(true);
  }

  /** Forget what was said. */
  cancel(): void {
    const { id } = this;
    if (this.state.phase === "idle") return;
    const opening = this.state.phase === "opening";
    this.end();
    // While opening there is no id yet; `open` closes it when it comes.
    if (!opening && id !== null) this.backend.cancel(id).catch(() => undefined);
  }

  dismissProblem(): void {
    if (this.state.problem) this.set({ problem: null });
  }

  onEvent(event: VoiceEvent): void {
    if (event.kind === "pack" || event.kind === "speaking" || event.kind === "turn" || event.id !== this.id || this.state.phase !== "listening") return;
    if (event.kind === "level") this.set({ levels: [...this.state.levels, event.level].slice(-METER_BARS) });
    else this.closed(event.reason);
  }

  /** The microphone closed by itself. What was said until then is written down, but not sent. */
  private closed(reason: EndReason): void {
    if (reason === "stopped") this.end("stopped");
    else void this.finish(false, reason === "microphone_lost" ? "microphone_lost" : null);
  }

  private async open(): Promise<void> {
    const turn = ++this.turn;
    this.set({ ...IDLE, phase: "opening" });
    let answer: VoiceAnswer<ListenId>;
    try {
      answer = await this.backend.start();
    } catch {
      if (turn === this.turn) this.end("failed");
      return;
    }
    if (turn !== this.turn) {
      // Cancelled meanwhile: close the microphone again.
      if (answer.outcome === "done") this.backend.cancel(answer.value).catch(() => undefined);
      return;
    }
    if (answer.outcome === "refused") return this.end(answer.problem);
    this.id = answer.value;
    this.set({ phase: "listening", since: this.now() });
    if (this.early) void this.finish(this.early === "let_go");
  }

  private async finish(send: boolean, problem: TalkProblem | null = null): Promise<void> {
    const { id, turn } = this;
    if (id === null) return;
    this.set({ phase: "writing", latched: false });
    let answer: VoiceAnswer<Listened | RecordedVoice>;
    try {
      answer = await (this.state.recording ? this.backend.finishMessage(id) : this.backend.finish(id));
    } catch {
      if (turn === this.turn) this.end("failed");
      return;
    }
    if (turn !== this.turn) {
      // Taken back while it was being written down: the sound does not stay either.
      if (answer.outcome === "done" && "recording" in answer.value && answer.value.recording) {
        this.backend.removeRecording(answer.value.recording.id).catch((e: unknown) => console.warn("a recording was not deleted yet", e));
      }
      return;
    }
    if (answer.outcome === "refused") return this.end(answer.problem);
    if (answer.value.heard.result === "nothing") return this.end(problem ?? "nothing_heard");
    const { text } = answer.value.heard;
    const kept = "recording" in answer.value ? answer.value : null;
    this.end(problem ?? (kept && !kept.recording ? "not_kept" : null));
    // A voice message is listened to before it goes out.
    this.onWords(text, { send: send && !kept, recording: kept?.recording ?? null });
  }
}

/** Spoken words behind what is already in the message box. */
export function joinWords(draft: string, words: string): string {
  return draft.trim() === "" ? words : `${draft.replace(/\s+$/, "")} ${words}`;
}

/** How far a download is, 0 to 100. */
export function percent(done: number, total: number): number {
  return total > 0 ? Math.min(100, Math.floor((done / total) * 100)) : 0;
}

/** 7 seconds is "0:07". */
export function clock(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** Words that were ready only after their conversation was left; its message box takes them when it opens again. */
const kept = new Map<string, string>();
export function keepWords(conversationId: string, words: string): void {
  kept.set(conversationId, joinWords(kept.get(conversationId) ?? "", words));
}
export const keptWords = (conversationId: string): string => kept.get(conversationId) ?? "";
export const dropKeptWords = (conversationId: string): void => void kept.delete(conversationId);
