import { describe, expect, it } from "vitest";
import type { ChatMessage, ChatPage } from "@/lib/api-chat";
import { READ_NOTHING, lastIncoming, messagesOf, startsNewTime, threadItems, timeLabel } from "./thread";

const base = new Date(2026, 11, 20, 12, 0).getTime();
const msg = (seq: number, who: "owner" | "system" | string, minute: number, kind: ChatMessage["kind"] = "chat"): ChatMessage => ({
  id: `m${seq}`,
  seq,
  channel_id: "ch",
  author: who === "owner" || who === "system" ? { type: who } : { type: "employee", id: who },
  kind,
  body: "text",
  payload: { kind },
  thread_root: null,
  references: { tasks: [], mentions: [], messages: [] },
  attachments: [],
  reply_count: 0,
  created_at: new Date(base + minute * 60_000).toISOString(),
  edited_at: null,
});
const page = (messages: ChatMessage[]): ChatPage => ({ employee_id: "e", channel_id: "ch", messages, has_more: false, last_read_message_id: null, unread: 0, deliveries: [], replies: [], queue: [] });
const shape = (items: ReturnType<typeof threadItems>) => items.map((i) => (i.type === "message" ? `${i.message.id}${i.first ? "(" : ""}${i.last ? ")" : ""}` : i.type));

describe("messagesOf", () => {
  it("merges pages oldest first without repeating a message", () => {
    const [a, b, c] = [msg(1, "e", 0), msg(2, "e", 1), msg(3, "e", 2)];
    expect(messagesOf([page([b, c]), page([a, b])]).map((m) => m.id)).toEqual(["m1", "m2", "m3"]);
    expect(messagesOf(undefined)).toEqual([]);
  });
});

describe("threadItems", () => {
  it("joins one author's messages sent close together", () => {
    expect(shape(threadItems([msg(1, "e", 0), msg(2, "e", 1), msg(3, "owner", 2), msg(4, "e", 3), msg(5, "e", 20)], null))).toEqual(["time", "m1(", "m2)", "m3()", "m4()", "m5()"]);
  });
  it("keeps different kinds of message apart", () => {
    expect(shape(threadItems([msg(1, "e", 0), msg(2, "e", 1, "question")], null))).toEqual(["time", "m1()", "m2()"]);
  });
  it("starts a new time after an hour or at midnight", () => {
    expect(shape(threadItems([msg(1, "e", 0), msg(2, "e", 61)], null))).toEqual(["time", "m1()", "time", "m2()"]);
    expect(startsNewTime(new Date(2026, 11, 20, 23, 59).toISOString(), new Date(2026, 11, 21, 0, 1).toISOString())).toBe(true);
    expect(startsNewTime(new Date(2026, 11, 20, 12, 0).toISOString(), new Date(2026, 11, 20, 12, 30).toISOString())).toBe(false);
  });
  it("marks once where reading stopped, before the first message from someone else", () => {
    const all = [msg(1, "e", 0), msg(2, "owner", 1), msg(3, "e", 2), msg(4, "e", 3)];
    expect(shape(threadItems(all, "m1"))).toEqual(["time", "m1()", "m2()", "new", "m3(", "m4)"]);
    // Nothing read at all: the line goes before their first message.
    expect(shape(threadItems([msg(1, "owner", 0), msg(2, "e", 1)], READ_NOTHING))).toEqual(["time", "m1()", "new", "m2()"]);
    expect(shape(threadItems(all, "m4"))).not.toContain("new");
    expect(shape(threadItems(all, null))).not.toContain("new");
    // The marker is further back than what is loaded: no line is better than a wrong one.
    expect(shape(threadItems(all, "older"))).not.toContain("new");
  });
});

describe("helpers", () => {
  it("reads up to the last message that is not the owner's", () => {
    expect(lastIncoming([msg(1, "e", 0), msg(2, "system", 1), msg(3, "owner", 2)])?.id).toBe("m2");
    expect(lastIncoming([msg(1, "owner", 0)])).toBeNull();
  });
  it("labels times by day", () => {
    const now = new Date(2026, 11, 20, 15, 0);
    expect(timeLabel(new Date(2026, 11, 20, 14, 38).toISOString(), now)).toMatch(/^Today 2:38/);
    expect(timeLabel(new Date(2026, 11, 19, 9, 0).toISOString(), now)).toMatch(/^Yesterday 9:00/);
    expect(timeLabel(new Date(2026, 11, 16, 9, 0).toISOString(), now)).toMatch(/^Wednesday 9:00/);
  });
});
