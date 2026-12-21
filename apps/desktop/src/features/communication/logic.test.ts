import { describe, expect, it } from "vitest";
import type { ChatMessage, ChatParticipant } from "@/lib/api-chat";
import type { PageAt, RecordCompany, RecordConversation, RecordThread } from "@/lib/api-communication";
import { groups, isMe, messagesIn, nameOf, newerPage, olderPage, peopleById, previewOf, snippet, titleOf, unreached } from "./logic";

const employee = (id: string): ChatParticipant => ({ type: "employee", id });
const person = (id: string, over: object = {}) => ({ id, name: id.toUpperCase(), title: "", retired: false, reads_channels: true, could_read: false, ...over });
const companies: RecordCompany[] = [{ id: "c", name: "Acme", people: [person("ada"), person("ben", { reads_channels: false }), person("cy", { reads_channels: false, retired: true })] }];
const people = peopleById(companies);
const talk = (over: Partial<RecordConversation>): RecordConversation => ({
  channel_id: "x",
  company_id: "c",
  kind: "channel",
  name: "Launch",
  topic: "",
  task_id: null,
  task_title: null,
  members: [],
  last_message: null,
  unread: 0,
  archived: false,
  chat_with: null,
  can_write: true,
  can_edit: true,
  created_at: "2026-12-21T10:00:00Z",
  ...over,
});
const message = (seq: number) => ({ id: `m${seq}`, seq }) as ChatMessage;
const page = (seqs: number[], has_more: boolean): RecordThread => ({ conversation: talk({}), messages: seqs.map(message), has_more });

describe("who wrote it", () => {
  it("knows the signed-in person, whoever they are", () => {
    const boss = { id: "u1", role: "manager" as const };
    expect(isMe({ type: "owner" }, { id: "u0", role: "owner" })).toBe(true);
    expect(isMe({ type: "owner" }, boss)).toBe(false);
    expect(isMe({ type: "person", id: "u1" }, boss)).toBe(true);
    expect(isMe({ type: "person", id: "u2" }, boss)).toBe(false);
    expect(nameOf({ type: "owner" }, people, boss)).toBe("Owner");
    expect(nameOf({ type: "owner" }, people, null)).toBe("You");
    expect(nameOf(employee("ada"), people, null)).toBe("ADA");
    expect(nameOf(employee("gone"), people, null)).toBe("Unknown person");
  });

  it("names a conversation by what it is", () => {
    expect(titleOf(talk({}), people)).toBe("Launch");
    expect(titleOf(talk({ kind: "announcements", name: "" }), people)).toBe("Announcements");
    expect(titleOf(talk({ kind: "task", name: "", task_title: "Fix login" }), people)).toBe("Fix login");
    expect(titleOf(talk({ kind: "direct", name: "", members: [employee("ada"), employee("ben")] }), people)).toBe("ADA · BEN");
    expect(titleOf(talk({ kind: "direct", name: "", members: [{ type: "owner" }, employee("ada")], chat_with: "ada" }), people)).toBe("ADA");
  });

  it("shows the last words with their writer", () => {
    expect(previewOf(null, people, null)).toBe("Nothing written yet");
    expect(previewOf({ id: "m", author: employee("ada"), kind: "chat", preview: "**Done** with it", created_at: "" }, people, null)).toBe("ADA: Done with it");
  });
});

describe("the list", () => {
  it("keeps the owner's own chats, colleagues' chats, channels and tasks apart", () => {
    const got = groups({
      conversations: [
        talk({ channel_id: "t", kind: "task" }),
        talk({ channel_id: "mine", kind: "direct", chat_with: "ada", unread: 2 }),
        talk({ channel_id: "a", kind: "announcements", unread: 1 }),
        talk({ channel_id: "theirs", kind: "direct" }),
        talk({ channel_id: "ch", unread: 3 }),
      ],
    });
    expect(got.map((g) => [g.key, g.conversations.map((c) => c.channel_id)])).toEqual([
      ["channels", ["a", "ch"]],
      ["between", ["theirs"]],
      ["mine", ["mine"]],
      ["tasks", ["t"]],
    ]);
    expect(groups({ conversations: [] })).toEqual([]);
  });

  it("says whom a message does not reach: members of a channel, everyone for an announcement", () => {
    expect(unreached(talk({ members: [employee("ada")] }), companies)).toEqual([]);
    expect(unreached(talk({ members: [employee("ada"), employee("ben"), employee("cy")] }), companies).map((p) => p.id)).toEqual(["ben"]);
    expect(unreached(talk({ kind: "announcements" }), companies).map((p) => p.id)).toEqual(["ben"]);
  });
});

describe("pages", () => {
  const before = (id: string): PageAt => ({ at: "before", message_id: id });

  it("goes up until there is nothing older, and never down from the newest", () => {
    expect(olderPage(page([5, 6], true), null)).toEqual(before("m5"));
    expect(olderPage(page([1, 2], false), before("m3"))).toBeNull();
    expect(newerPage(page([5, 6], true), null)).toBeNull();
  });

  it("goes both ways from a message in the middle", () => {
    const at: PageAt = { at: "up_to", message_id: "m6" };
    expect(olderPage(page([5, 6], true), at)).toEqual(before("m5"));
    expect(newerPage(page([5, 6], true), at)).toEqual({ at: "after", message_id: "m6" });
    const after: PageAt = { at: "after", message_id: "m6" };
    expect(newerPage(page([7, 8], true), after)).toEqual({ at: "after", message_id: "m8" });
    expect(newerPage(page([7, 8], false), after)).toBeNull();
    expect(newerPage(page([], false), after)).toBeNull();
    // Reading everything again starts at the newest page and must meet the one it came from.
    expect(olderPage(page([7, 8], false), after)).toEqual({ at: "up_to", message_id: "m6" });
  });

  it("puts overlapping pages in order, each message once", () => {
    expect(messagesIn([page([3, 4], true), page([1, 2, 3], false)]).map((m) => m.seq)).toEqual([1, 2, 3, 4]);
    expect(messagesIn(undefined)).toEqual([]);
  });
});

describe("snippet", () => {
  it("shows the words around what was found, also with other accents", () => {
    const text = `${"start ".repeat(40)}Zażółć gęślą jaźń ${"end ".repeat(80)}`;
    const got = snippet(text, "GESLA");
    expect(got).toContain("gęślą jaźń");
    expect(got.startsWith("…")).toBe(true);
    expect(got.endsWith("…")).toBe(true);
    expect(snippet("Short and **bold**", "bold")).toBe("Short and bold");
    expect(snippet("No match here", "zzz")).toBe("No match here");
  });
});
