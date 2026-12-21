/**
 * Hands-free talking: the microphone stays open and every turn of the owner
 * comes back as words. No DOM and no React (`handsFree.test.ts`).
 */
import type { ListenId, TurnState, VoiceAnswer, VoiceEvent, VoiceProblem } from "@/lib/api-voice";

export type HandsFreeProblem = VoiceProblem | "failed" | "quiet";

export interface HandsFreeState {
  phase: "off" | "opening" | "on";
  turn: TurnState;
  /** How loud it is, 0 to 1. */
  level: number;
  problem: HandsFreeProblem | null;
}

export interface HandsFreeBackend {
  handsFreeStart: () => Promise<VoiceAnswer<ListenId>>;
  /** Answers when the owner has finished their next turn, or when it has ended. */
  handsFreeNext: (id: ListenId) => Promise<VoiceAnswer<string>>;
  cancel: (id: ListenId | null) => Promise<void>;
}

/**
 * What to do with words said while a reply is written. They are the owner's next message only
 * as long as the owner goes on with this: after "Stop", or with hands-free off, they decide.
 */
export function waitingWords({ on, busy, stopping }: { on: boolean; busy: boolean; stopping: boolean }): "send" | "wait" | "message_box" {
  if (!on || stopping) return "message_box";
  return busy ? "wait" : "send";
}

const OFF: HandsFreeState = { phase: "off", turn: "waiting", level: 0, problem: null };

export class HandsFree {
  private state: HandsFreeState = OFF;
  private id: ListenId | null = null;
  /** Counts starts and stops, so that nothing of an earlier one is taken for this one's. */
  private round = 0;
  private listeners = new Set<() => void>();

  constructor(
    private readonly backend: HandsFreeBackend,
    private readonly onWords: (text: string) => void,
  ) {}

  get = (): HandsFreeState => this.state;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(next: Partial<HandsFreeState>): void {
    this.state = { ...this.state, ...next };
    this.listeners.forEach((l) => l());
  }
  private end(problem: HandsFreeProblem | null): void {
    this.round += 1;
    this.id = null;
    this.set({ ...OFF, problem });
  }

  async start(): Promise<void> {
    if (this.state.phase !== "off") return;
    const round = ++this.round;
    this.set({ ...OFF, phase: "opening" });
    let answer: VoiceAnswer<ListenId>;
    try {
      answer = await this.backend.handsFreeStart();
    } catch {
      if (round === this.round) this.end("failed");
      return;
    }
    if (round !== this.round) {
      // Switched off meanwhile: close the microphone again.
      if (answer.outcome === "done") this.backend.cancel(answer.value).catch(() => undefined);
      return;
    }
    if (answer.outcome === "refused") return this.end(answer.problem);
    this.id = answer.value;
    this.set({ phase: "on" });
    await this.listen(answer.value, round);
  }

  private async listen(id: ListenId, round: number): Promise<void> {
    for (;;) {
      let next: VoiceAnswer<string>;
      try {
        next = await this.backend.handsFreeNext(id);
      } catch {
        // The app was locked, for example. The microphone does not stay open without the screen.
        if (round === this.round) this.stop("failed");
        return;
      }
      if (round !== this.round) return;
      // Its end was told by an event, with the reason; this is for one that was missed.
      if (next.outcome === "refused") return this.end(null);
      this.onWords(next.value);
    }
  }

  stop(problem: HandsFreeProblem | null = null): void {
    const { id } = this;
    if (this.state.phase === "off") {
      if (this.state.problem !== problem) this.set({ problem });
      return;
    }
    this.end(problem);
    // While opening there is no id yet; `start` closes it when it comes.
    if (id !== null) this.backend.cancel(id).catch(() => undefined);
  }

  onEvent(event: VoiceEvent): void {
    if (event.kind === "pack" || event.kind === "speaking" || this.id === null || event.id !== this.id) return;
    if (event.kind === "level") this.set({ level: event.level });
    else if (event.kind === "turn") this.set({ turn: event.state });
    else this.end(event.reason === "too_long" ? "quiet" : event.reason === "failed" ? "engine_failed" : event.reason);
  }
}
