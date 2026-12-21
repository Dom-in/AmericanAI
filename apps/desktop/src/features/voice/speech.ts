/**
 * What is being read aloud, for the whole window: one answer at a time. No DOM and no React
 * (`speech.test.ts`). The owner starts it with a button on a message; with "read new answers
 * aloud" switched on, answers are read as they arrive in the open conversation.
 */
import type { SpeakId, VoiceAnswer, VoiceEvent, VoiceProblem } from "@/lib/api-voice";
import { Reader, pieces } from "./speakable";

export type SpeechProblem = VoiceProblem | "nothing_to_read" | "failed";

export interface SpeechState {
  /** The message being read; for an answer that is still being written, its conversation. */
  key: string | null;
  phase: "idle" | "preparing" | "speaking";
  problem: SpeechProblem | null;
  /** No voice was chosen yet: ask, then read this. */
  asking: { key: string; text: string } | null;
}

export interface SpeechBackend {
  start: () => Promise<VoiceAnswer<SpeakId>>;
  add: (id: SpeakId, text: string) => Promise<boolean>;
  end: (id: SpeakId) => Promise<void>;
  stop: (id: SpeakId) => Promise<void>;
}

interface Session {
  id: SpeakId | null;
  key: string;
  reader: Reader;
  /** The conversation whose answer is still being written. */
  live: string | null;
  automatic: boolean;
  /** Keeps the pieces in order. */
  sending: Promise<unknown>;
}

const IDLE: SpeechState = { key: null, phase: "idle", problem: null, asking: null };
/** The finished message follows its last words within moments. */
const MESSAGE_FOLLOWS_MS = 6000;

export class Speech {
  private state: SpeechState = IDLE;
  private session: Session | null = null;
  /** New answers that wait for their turn. */
  private queue: { key: string; text: string }[] = [];
  /** Conversations whose current answer the owner does not want to hear further. */
  private silenced = new Map<string, Reader>();
  private listeners = new Set<() => void>();

  constructor(private readonly backend: SpeechBackend) {}

  get = (): SpeechState => this.state;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };
  private set(next: Partial<SpeechState>): void {
    this.state = { ...this.state, ...next };
    this.listeners.forEach((l) => l());
  }

  /** The owner pressed "Read aloud". */
  say(key: string, text: string): void {
    this.queue = [];
    this.read(key, text, false);
  }

  stop(): void {
    this.queue = [];
    const { session } = this;
    if (session?.live) this.silenced.set(session.live, session.reader);
    if (session && session.id !== null) this.backend.stop(session.id).catch(() => undefined);
    this.session = null;
    this.set({ ...IDLE, asking: this.state.asking });
  }

  dismiss(): void {
    this.set({ problem: null, asking: null });
  }

  /** An answer in the open conversation, as far as it is written. */
  grow(conversation: string, text: string): void {
    if (this.silenced.has(conversation)) return;
    let { session } = this;
    if (session === null) {
      const reader = new Reader();
      const first = reader.next(text, false);
      if (first === "") return;
      session = this.begin(conversation, reader, true, conversation);
      this.send(session, first);
    } else if (session.live === conversation) this.send(session, session.reader.next(text, false));
  }

  isLive = (conversation: string): boolean => this.session?.live === conversation;

  /** A finished answer arrived in the open conversation. */
  complete(conversation: string, key: string, text: string): void {
    const silenced = this.silenced.get(conversation);
    if (silenced?.isPartOf(text)) return void this.silenced.delete(conversation);
    const { session } = this;
    if (session?.live === conversation && session.reader.isPartOf(text)) {
      session.key = key;
      this.set({ key });
      this.send(session, session.reader.next(text, true));
      this.close(session);
    } else if (session) this.queue.push({ key, text });
    else this.read(key, text, true);
  }

  /** The answer is not being written any more. Its message usually follows. */
  over(conversation: string): void {
    const { session } = this;
    const reader = this.silenced.get(conversation);
    setTimeout(() => {
      if (session?.live === conversation) this.close(session);
      if (reader && this.silenced.get(conversation) === reader) this.silenced.delete(conversation);
    }, MESSAGE_FOLLOWS_MS);
  }

  /** The answer was stopped or failed: do not go on about it. */
  drop(conversation: string): void {
    if (this.session?.live === conversation) this.stop();
    this.silenced.delete(conversation);
  }

  onEvent(event: VoiceEvent): void {
    const { session } = this;
    if (event.kind !== "speaking" || !session || event.id !== session.id) return;
    if (event.state === "speaking") this.set({ phase: "speaking" });
    else if (event.state === "ended") this.ended(session, event.problem);
  }

  private read(key: string, text: string, automatic: boolean): void {
    const reader = new Reader();
    const words = reader.next(text, true);
    if (words === "") {
      if (!automatic) {
        this.stop();
        this.set({ problem: "nothing_to_read" });
      } else this.next();
      return;
    }
    const session = this.begin(key, reader, automatic, null, text);
    this.send(session, words);
    this.close(session);
  }

  private begin(key: string, reader: Reader, automatic: boolean, live: string | null, whole = ""): Session {
    const before = this.session;
    if (before?.live) this.silenced.set(before.live, before.reader);
    const session: Session = { id: null, key, reader, live, automatic, sending: Promise.resolve() };
    this.session = session;
    this.set({ key, phase: "preparing", problem: null, asking: null });
    session.sending = this.backend.start().then(
      (answer) => {
        if (answer.outcome === "done") {
          session.id = answer.value;
          // Stopped while it was starting.
          if (this.session !== session) this.backend.stop(answer.value).catch(() => undefined);
        } else if (this.session === session) {
          if (answer.problem === "not_installed" && !automatic) {
            this.session = null;
            this.set({ ...IDLE, asking: { key, text: whole } });
          } else this.ended(session, answer.problem);
        }
      },
      () => this.ended(session, "failed"),
    );
    return session;
  }

  private send(session: Session, words: string): void {
    for (const piece of pieces(words))
      session.sending = session.sending.then(async () => {
        if (this.session !== session || session.id === null) return;
        const going = await this.backend.add(session.id, piece).catch(() => false);
        // Its own end is told by an event; this is for an end that was missed.
        if (!going) this.ended(session, null);
      });
  }

  private close(session: Session): void {
    session.live = null;
    session.sending = session.sending.then(() => {
      if (this.session === session && session.id !== null) return this.backend.end(session.id).catch(() => undefined);
    });
  }

  private ended(session: Session, problem: SpeechProblem | null): void {
    if (this.session !== session) return;
    // Ended before the answer did: the owner began to speak, or everything was stopped.
    if (session.live) this.silenced.set(session.live, session.reader);
    if (session.live || problem) this.queue = [];
    this.session = null;
    this.set({ ...IDLE, problem });
    this.next();
  }

  private next(): void {
    const next = this.queue.shift();
    if (next) this.read(next.key, next.text, true);
  }
}
