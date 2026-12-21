import { beforeEach, expect, it, vi } from "vitest";
import type { VoiceAnswer } from "@/lib/api-voice";
import { HandsFree, waitingWords, type HandsFreeBackend } from "./handsFree";

const settle = () => new Promise((r) => setTimeout(r, 0));
const done = <T>(value: T): VoiceAnswer<T> => ({ outcome: "done", value });

let words: string[];
let say: (answer: VoiceAnswer<string>) => void;
let backend: { [K in keyof HandsFreeBackend]: ReturnType<typeof vi.fn<HandsFreeBackend[K]>> };
let hands: HandsFree;

beforeEach(() => {
  words = [];
  backend = {
    handsFreeStart: vi.fn(async () => done(4)),
    handsFreeNext: vi.fn(() => new Promise<VoiceAnswer<string>>((r) => (say = r))),
    cancel: vi.fn(async () => undefined),
  };
  hands = new HandsFree(backend, (w) => words.push(w));
});

it("is off until it is switched on, and hands over turn after turn", async () => {
  expect(hands.get().phase).toBe("off");
  expect(backend.handsFreeStart).not.toHaveBeenCalled();
  void hands.start();
  await settle();
  hands.onEvent({ kind: "turn", id: 4, state: "speaking" });
  hands.onEvent({ kind: "level", id: 9, level: 1 });
  expect(hands.get()).toMatchObject({ phase: "on", turn: "speaking", level: 0 });
  for (const w of ["Raz.", "Dwa."]) {
    say(done(w));
    await settle();
  }
  expect(words).toEqual(["Raz.", "Dwa."]);
});

it("switched off, it closes the microphone and takes no more words", async () => {
  void hands.start();
  await settle();
  hands.stop();
  expect(backend.cancel).toHaveBeenCalledExactlyOnceWith(4);
  say(done("too late"));
  await settle();
  expect(words).toEqual([]);
  expect(backend.handsFreeNext).toHaveBeenCalledTimes(1);
  expect(hands.get()).toMatchObject({ phase: "off", problem: null });
});

it("switched off while the microphone opens, it is closed as soon as it is open", async () => {
  void hands.start();
  hands.stop();
  await settle();
  expect(backend.cancel).toHaveBeenCalledExactlyOnceWith(4);
  expect(backend.handsFreeNext).not.toHaveBeenCalled();
  expect(hands.get().phase).toBe("off");
});

it("words that wait for a reply are not sent after Stop, or with hands-free off", () => {
  expect(waitingWords({ on: true, busy: true, stopping: false })).toBe("wait");
  expect(waitingWords({ on: true, busy: false, stopping: false })).toBe("send");
  expect(waitingWords({ on: true, busy: true, stopping: true })).toBe("message_box");
  for (const busy of [true, false]) expect(waitingWords({ on: false, busy, stopping: false })).toBe("message_box");
});

it("says why it ended", async () => {
  for (const [reason, problem] of [
    ["quiet", "quiet"],
    ["failed", "engine_failed"],
    ["stopped", "stopped"],
    ["microphone_lost", "microphone_lost"],
  ] as const) {
    void hands.start();
    await settle();
    hands.onEvent({ kind: "ended", id: 4, reason });
    say({ outcome: "refused", problem: "not_listening" });
    await settle();
    expect(hands.get()).toMatchObject({ phase: "off", problem });
  }
  backend.handsFreeStart.mockResolvedValue({ outcome: "refused", problem: "no_microphone" });
  await hands.start();
  expect(hands.get()).toMatchObject({ phase: "off", problem: "no_microphone" });
});

it("a screen that may not listen any more closes the microphone", async () => {
  backend.handsFreeNext.mockRejectedValue(new Error("locked"));
  await hands.start();
  expect(backend.cancel).toHaveBeenCalledWith(4);
  expect(hands.get().problem).toBe("failed");
});
