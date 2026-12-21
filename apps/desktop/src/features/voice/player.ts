/** Which recording is playing and where it is. No DOM and no React (`player.test.ts`). */
import type { SpeakId, VoiceAnswer, VoiceEvent } from "@/lib/api-voice";

export interface PlayerState {
  /** The recording last played, also while it is paused. */
  id: string | null;
  playing: boolean;
  /** Where it was at `since`. */
  fromMs: number;
  /** When the sound began, or null until it does. */
  since: number | null;
  failed: boolean;
}

interface Backend {
  play: (id: string, fromMs: number) => Promise<VoiceAnswer<SpeakId>>;
  stop: (id: SpeakId) => Promise<void>;
}

const NOTHING: PlayerState = { id: null, playing: false, fromMs: 0, since: null, failed: false };

export class Player {
  private state: PlayerState = NOTHING;
  private voice: SpeakId | null = null;
  private turn = 0;
  /** Began to sound before the answer with its number arrived. */
  private early: SpeakId | null = null;
  private listeners = new Set<() => void>();

  constructor(
    private readonly backend: Backend,
    private readonly now: () => number = Date.now,
  ) {}

  get = (): PlayerState => this.state;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(next: Partial<PlayerState>): void {
    this.state = { ...this.state, ...next };
    this.listeners.forEach((l) => l());
  }

  position(id: string): number {
    const { state } = this;
    return state.id === id ? state.fromMs + (state.since === null ? 0 : this.now() - state.since) : 0;
  }

  async play(id: string, fromMs = this.position(id)): Promise<void> {
    const turn = ++this.turn;
    this.voice = null;
    this.early = null;
    this.set({ id, playing: true, fromMs, since: null, failed: false });
    const answer = await this.backend.play(id, Math.round(fromMs)).catch(() => null);
    if (turn !== this.turn) {
      if (answer?.outcome === "done") this.backend.stop(answer.value).catch(() => undefined);
    } else if (answer?.outcome === "done") {
      this.voice = answer.value;
      if (this.early === answer.value) this.set({ since: this.now() });
    } else this.set({ playing: false, failed: true });
  }

  pause(): void {
    if (this.state.id === null) return;
    const { voice } = this;
    this.turn += 1;
    this.voice = null;
    this.set({ playing: false, fromMs: this.position(this.state.id), since: null });
    if (voice !== null) this.backend.stop(voice).catch(() => undefined);
  }

  seek(id: string, ms: number): void {
    if (this.state.id === id && this.state.playing) void this.play(id, ms);
    else if (!this.state.playing) this.set({ ...NOTHING, id, fromMs: ms });
  }

  onEvent(event: VoiceEvent): void {
    if (event.kind !== "speaking" || !this.state.playing) return;
    if (event.state === "speaking") {
      if (event.id === this.voice) this.set({ since: this.now() });
      else this.early = event.id;
    } else if (event.state === "ended" && event.id === this.voice) {
      this.voice = null;
      this.set({ playing: false, fromMs: 0, since: null, failed: event.problem !== null });
    }
  }
}

const HEADER_BYTES = 44;
/** 16-bit samples at 16 kHz. */
export const lengthMs = (sizeBytes: number): number => Math.max(0, sizeBytes - HEADER_BYTES) / 32;
