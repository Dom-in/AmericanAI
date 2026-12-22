import { describe, expect, it } from "vitest";
import type { ChatMessage } from "./api-chat";
import type { ChatLessons } from "./api-learned";
import { rememberable, workBefore } from "./remember";

const at = (h: number) => `2026-12-21T${String(h).padStart(2, "0")}:00:00Z`;
const said = (id: string, h: number, who: "owner" | "employee" = "owner") => ({ id, created_at: at(h), author: { type: who } }) as unknown as ChatMessage;
const lessons = (extra: Partial<ChatLessons> = {}): ChatLessons => ({ offered: true, work: [{ task_id: "t2", title: "Menu", finished_at: at(12) }, { task_id: "t1", title: "Prices", finished_at: at(9) }], remembered: [], ...extra });

describe("remembering a message", () => {
  it("offers it on own messages after finished work, in words on the latest", () => {
    const all = [said("early", 8), said("a", 10), said("reply", 11, "employee"), said("b", 13)];
    expect([...rememberable(lessons(), all)]).toEqual([["b", "ask"], ["a", "offer"]]);
    expect(workBefore(lessons(), said("a", 10)).map((w) => w.task_id)).toEqual(["t1"]);
  });

  it("says what is remembered and does not ask about an older one instead", () => {
    const all = [said("a", 10), said("b", 13)];
    expect([...rememberable(lessons({ remembered: ["b"] }), all)]).toEqual([["b", "done"], ["a", "offer"]]);
  });

  it("offers nothing without finished work, or while learning is off", () => {
    expect(rememberable(lessons({ work: [] }), [said("a", 10)]).size).toBe(0);
    expect(rememberable(lessons({ offered: false }), [said("a", 10)]).size).toBe(0);
    expect(rememberable(undefined, [said("a", 10)]).size).toBe(0);
  });
});
