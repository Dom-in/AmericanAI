import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SpeakId, VoiceAnswer, VoiceProblem } from "@/lib/api-voice";
import { Speech } from "./speech";

/** Notes what the voice was told; the test says what it answers. */
function setup(refuse: VoiceProblem | null = null) {
  const told: string[] = [];
  let last = 0;
  const speech = new Speech({
    start: async (): Promise<VoiceAnswer<SpeakId>> => (refuse ? { outcome: "refused", problem: refuse } : { outcome: "done", value: ++last }),
    add: async (id, text) => (told.push(`${id}: ${text}`), true),
    end: async (id) => void told.push(`${id} end`),
    stop: async (id) => void told.push(`${id} stop`),
  });
  const says = (id: number, state: "speaking" | "ended", problem: VoiceProblem | null = null) => speech.onEvent(state === "ended" ? { kind: "speaking", id, state, problem } : { kind: "speaking", id, state });
  return { speech, told, says };
}
const settle = () => vi.advanceTimersByTimeAsync(0);

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

describe("Speech", () => {
  it("reads a message on request and ends", async () => {
    const { speech, told, says } = setup();
    speech.say("m1", "**Gotowe.** Kod:\n```\nx\n```");
    expect(speech.get()).toMatchObject({ key: "m1", phase: "preparing" });
    await settle();
    expect(told).toEqual(["1: Gotowe. Kod:", "1 end"]);
    says(1, "speaking");
    expect(speech.get().phase).toBe("speaking");
    says(1, "ended");
    expect(speech.get()).toMatchObject({ key: null, phase: "idle", problem: null });
  });

  it("asks for a voice first and says why something cannot be read", async () => {
    const first = setup("not_installed").speech;
    first.say("m1", "Tak.");
    await settle();
    expect(first.get()).toMatchObject({ phase: "idle", asking: { key: "m1", text: "Tak." } });
    first.dismiss();
    // By itself it never opens a dialog.
    first.complete("c", "m2", "Tak.");
    await settle();
    expect(first.get()).toMatchObject({ asking: null, problem: "not_installed" });

    const { speech, says } = setup();
    speech.say("m1", "```\nonly code\n```");
    expect(speech.get().problem).toBe("nothing_to_read");
    speech.say("m1", "Tak.");
    await settle();
    says(1, "ended", "no_voice_for_language");
    expect(speech.get().problem).toBe("no_voice_for_language");
  });

  it("reads an answer while it is written and its end from the finished message", async () => {
    const { speech, told } = setup();
    speech.grow("c", "Pierwsze zda");
    speech.grow("c", "Pierwsze zdanie. Dru");
    speech.grow("c", "Pierwsze zdanie. Drugie. Trz");
    await settle();
    expect(told).toEqual(["1: Pierwsze zdanie.", "1: Drugie."]);
    speech.over("c");
    speech.complete("c", "m1", "Pierwsze zdanie. Drugie. Trzecie");
    expect(speech.get().key).toBe("m1");
    await vi.advanceTimersByTimeAsync(10_000);
    expect(told).toEqual(["1: Pierwsze zdanie.", "1: Drugie.", "1: Trzecie.", "1 end"]);
  });

  it("ends by itself when no finished message follows", async () => {
    const { speech, told } = setup();
    speech.grow("c", "Pierwsze zdanie. Dru");
    speech.over("c");
    await vi.advanceTimersByTimeAsync(10_000);
    expect(told.at(-1)).toBe("1 end");
  });

  it("is quiet about the rest of an answer the owner stopped, and reads the next one", async () => {
    const { speech, told } = setup();
    speech.grow("c", "Pierwsze zdanie. Dru");
    await settle();
    speech.stop();
    speech.grow("c", "Pierwsze zdanie. Drugie zdanie. Trz");
    speech.complete("c", "m1", "Pierwsze zdanie. Drugie zdanie. Trzecie.");
    await settle();
    expect(told).toEqual(["1: Pierwsze zdanie.", "1 stop"]);
    speech.complete("c", "m2", "Następna odpowiedź.");
    await settle();
    expect(told.slice(2)).toEqual(["2: Następna odpowiedź.", "2 end"]);
  });

  it("is quiet about it too when speaking to the app ended the reading", async () => {
    const { speech, told, says } = setup();
    speech.grow("c", "Pierwsze zdanie. Dru");
    await settle();
    says(1, "ended");
    speech.complete("c", "m1", "Pierwsze zdanie. Drugie.");
    await settle();
    expect(told).toEqual(["1: Pierwsze zdanie."]);
  });

  it("reads new answers one after the other; a press on a button goes first", async () => {
    const { speech, told, says } = setup();
    speech.complete("c", "m1", "Raz.");
    speech.complete("c", "m2", "Dwa.");
    await settle();
    says(1, "ended");
    await settle();
    expect(told).toEqual(["1: Raz.", "1 end", "2: Dwa.", "2 end"]);
    speech.complete("c", "m3", "Trzy.");
    speech.say("m0", "Stare.");
    await settle();
    says(3, "ended");
    await settle();
    expect(told.slice(4)).toEqual(["3: Stare.", "3 end"]);
  });

  it("closes a voice that was stopped while it was starting", async () => {
    const { speech, told } = setup();
    speech.say("m1", "Tak.");
    speech.stop();
    await settle();
    expect(told).toEqual(["1 stop"]);
  });
});
