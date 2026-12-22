import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Attachment } from "@/lib/api-attachments";
import type { ListenId, Listened, RecordedVoice, VoiceAnswer } from "@/lib/api-voice";
import { TAP_MS, Talk, clock, joinWords, percent, type OnWords, type TalkBackend } from "./talk";

const said = (text: string): VoiceAnswer<Listened> => ({ outcome: "done", value: { heard: { result: "text", text }, seconds: 1 } });
const file = { id: "r", kind: "voice" } as Attachment;
const kept = (recording: Attachment | null): VoiceAnswer<RecordedVoice> => ({ outcome: "done", value: { heard: { result: "text", text: "Dzień dobry." }, seconds: 1, recording, refusal: null } });
const settle = () => new Promise((r) => setTimeout(r, 0));

let time = 0;
let words: ReturnType<typeof vi.fn<OnWords>>;
let backend: { [K in keyof TalkBackend]: ReturnType<typeof vi.fn<TalkBackend[K]>> };
let talk: Talk;
let hideSign: () => void;

beforeEach(() => {
  time = 1000;
  words = vi.fn();
  backend = { start: vi.fn(async () => ({ outcome: "done", value: 7 })), finish: vi.fn(async () => said("Dzień dobry.")), finishMessage: vi.fn(async () => kept(file)), cancel: vi.fn(async () => undefined), removeRecording: vi.fn(async () => undefined) };
  talk = new Talk(backend, words, () => time);
  hideSign = talk.showSign();
});

describe("holding", () => {
  it("listens while held and sends the words when let go", async () => {
    talk.press();
    expect(talk.get().phase).toBe("opening");
    await settle();
    expect(talk.get().phase).toBe("listening");
    time += 2000;
    talk.release();
    expect(talk.get().phase).toBe("writing");
    await settle();
    expect(backend.finish).toHaveBeenCalledExactlyOnceWith(7);
    expect(words).toHaveBeenCalledExactlyOnceWith("Dzień dobry.", { send: true, recording: null });
    expect(talk.get()).toMatchObject({ phase: "idle", problem: null });
  });

  it("let go before the microphone was open still ends it", async () => {
    let open = (_: VoiceAnswer<ListenId>) => {};
    backend.start.mockReturnValue(new Promise((r) => (open = r)));
    talk.press();
    time += TAP_MS + 1;
    talk.release();
    open({ outcome: "done", value: 3 });
    await settle();
    expect(backend.finish).toHaveBeenCalledWith(3);
  });

  it("another window taking the keys ends it without sending", async () => {
    talk.press();
    await settle();
    talk.release(false);
    await settle();
    expect(words).toHaveBeenCalledWith("Dzień dobry.", { send: false, recording: null });
  });
});

describe("a voice message", () => {
  it("runs until it is ended, keeps the sound and is never sent by itself", async () => {
    talk.record();
    await settle();
    expect(talk.get()).toMatchObject({ phase: "listening", latched: true, recording: true });
    talk.release();
    expect(talk.get().phase).toBe("listening");
    talk.record();
    await settle();
    expect(backend.finishMessage).toHaveBeenCalledExactlyOnceWith(7);
    expect(backend.finish).not.toHaveBeenCalled();
    expect(words).toHaveBeenCalledExactlyOnceWith("Dzień dobry.", { send: false, recording: file });
    // The next press is an ordinary one again.
    talk.press();
    expect(talk.get().recording).toBe(false);
  });

  it("keeps the words when the sound could not be kept, and says so", async () => {
    backend.finishMessage.mockResolvedValue(kept(null));
    talk.record();
    await settle();
    talk.record();
    await settle();
    expect(words).toHaveBeenCalledExactlyOnceWith("Dzień dobry.", { send: false, recording: null });
    expect(talk.get().problem).toBe("not_kept");
  });
});

describe("a short press", () => {
  it("keeps listening until the next press", async () => {
    talk.press();
    await settle();
    time += TAP_MS - 1;
    talk.release();
    expect(talk.get()).toMatchObject({ phase: "listening", latched: true });
    time += 60_000;
    talk.press();
    talk.release();
    await settle();
    expect(words).toHaveBeenCalledExactlyOnceWith("Dzień dobry.", { send: true, recording: null });
    expect(talk.get().phase).toBe("idle");
  });

  it("works the same from the keyboard", async () => {
    talk.toggle();
    await settle();
    expect(talk.get()).toMatchObject({ phase: "listening", latched: true });
    talk.toggle();
    await settle();
    expect(words).toHaveBeenCalledOnce();
  });
});

describe("cancelling", () => {
  it("forgets the words, also when they are already being written down", async () => {
    talk.press();
    await settle();
    talk.cancel();
    expect(backend.cancel).toHaveBeenCalledWith(7);
    talk.press();
    await settle();
    time += 1000;
    talk.release();
    talk.cancel();
    await settle();
    expect(words).not.toHaveBeenCalled();
    expect(talk.get().phase).toBe("idle");
  });

  it("deletes the sound of a voice message that was already being written down", async () => {
    talk.record();
    await settle();
    talk.record();
    expect(talk.get().phase).toBe("writing");
    talk.cancel();
    expect(backend.cancel).toHaveBeenCalledExactlyOnceWith(7);
    await settle();
    expect(backend.removeRecording).toHaveBeenCalledExactlyOnceWith("r");
    expect(words).not.toHaveBeenCalled();
  });

  it("closes a microphone that opens afterwards", async () => {
    talk.press();
    talk.cancel();
    await settle();
    expect(backend.cancel).toHaveBeenCalledExactlyOnceWith(7);
    expect(talk.get().phase).toBe("idle");
  });
});

describe("the microphone closing by itself", () => {
  it("keeps what was said, unsent", async () => {
    for (const reason of ["too_long", "microphone_lost"] as const) {
      talk.press();
      await settle();
      talk.onEvent({ kind: "ended", id: 7, reason });
      await settle();
      expect(words).toHaveBeenLastCalledWith("Dzień dobry.", { send: false, recording: null });
      expect(talk.get().problem).toBe(reason === "microphone_lost" ? "microphone_lost" : null);
    }
  });

  it("after Stop everything nothing is written down", async () => {
    talk.press();
    await settle();
    talk.onEvent({ kind: "ended", id: 6, reason: "stopped" });
    expect(talk.get().phase).toBe("listening");
    talk.onEvent({ kind: "ended", id: 7, reason: "stopped" });
    expect(talk.get()).toMatchObject({ phase: "idle", problem: "stopped" });
    expect(backend.finish).not.toHaveBeenCalled();
  });
});

describe("problems", () => {
  it("are said and go away with the next press", async () => {
    backend.start.mockResolvedValueOnce({ outcome: "refused", problem: "microphone_refused" });
    talk.press();
    await settle();
    expect(talk.get()).toMatchObject({ phase: "idle", problem: "microphone_refused" });
    backend.finish.mockResolvedValueOnce({ outcome: "done", value: { heard: { result: "nothing" }, seconds: 1 } });
    talk.press();
    expect(talk.get().problem).toBeNull();
    await settle();
    time += 1000;
    talk.release();
    await settle();
    expect(talk.get().problem).toBe("nothing_heard");
    backend.start.mockRejectedValueOnce(new Error("locked"));
    talk.press();
    await settle();
    expect(talk.get().problem).toBe("failed");
    expect(words).not.toHaveBeenCalled();
  });
});

it("small helpers", () => {
  expect(joinWords("  ", "Tak.")).toBe("Tak.");
  expect(joinWords("Hej \n", "Tak.")).toBe("Hej Tak.");
  expect([percent(0, 0), percent(1, 3), percent(5, 4)]).toEqual([0, 33, 100]);
  expect([clock(7999), clock(125_000)]).toEqual(["0:07", "2:05"]);
});

describe("the line that says the microphone is on", () => {
  it("closes the microphone when it goes, such as when the conversation cannot be shown", async () => {
    talk.press();
    await settle();
    expect(talk.get().phase).toBe("listening");
    hideSign();
    expect(backend.cancel).toHaveBeenCalledExactlyOnceWith(7);
    expect(talk.get().phase).toBe("idle");
    expect(words).not.toHaveBeenCalled();
  });

  it("closes a microphone that was still opening", async () => {
    talk.press();
    hideSign();
    await settle();
    expect(backend.cancel).toHaveBeenCalledExactlyOnceWith(7);
  });

  it("is needed to open the microphone at all", () => {
    hideSign();
    talk.press();
    talk.toggle();
    expect(backend.start).not.toHaveBeenCalled();
    expect(talk.get().phase).toBe("idle");
  });

  it("keeps words that are already being written down", async () => {
    talk.press();
    await settle();
    time += 2000;
    talk.release();
    hideSign();
    await settle();
    expect(words).toHaveBeenCalledOnce();
  });
});
