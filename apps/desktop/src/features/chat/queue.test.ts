import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QueryClient } from "@tanstack/react-query";

const post = vi.hoisted(() => vi.fn());
const list = vi.hoisted(() => vi.fn());
const reply = vi.hoisted(() => vi.fn());
vi.mock("@/lib/api-chat-tools", () => ({ chatToolsApi: { reply } }));
vi.mock("@/lib/api-chat", () => ({ chatApi: { post, list } }));

import type { ChatPresence } from "@/lib/api-chat";
import { queryKeys } from "@/lib/events";
import { addFollowUp, followUps, newFollowUp, readyToSend, removeFollowUp, sendFollowUp, watchFollowUps } from "./queue";

const person = (presence: ChatPresence) => ({
  unread: 0,
  companies: [{ id: "c", name: "C", departments: [], employees: [{ employee_id: "a", name: "A", title: "", department_id: null, retired: false, channel_id: null, last_message: null, unread: 0, activity: { presence, reason: null, run_id: null, task_id: null } }] }],
});

beforeEach(() => {
  vi.stubGlobal("window", { localStorage: { getItem: () => null, setItem: () => undefined } });
  followUps.set([]);
  post.mockReset().mockResolvedValue({});
  list.mockReset();
});
afterEach(() => vi.unstubAllGlobals());

describe("readyToSend", () => {
  const a = newFollowUp("a", "1");
  const b = newFollowUp("a", "2");
  it("sends only to someone free, and nothing during the emergency stop", () => {
    expect(readyToSend([a], () => "idle", false)).toEqual([a]);
    for (const p of ["working", "on_hold", "waiting_for_you"] as const) expect(readyToSend([a], () => p, false)).toEqual([]);
    expect(readyToSend([a], () => null, false)).toEqual([]);
    expect(readyToSend([a], () => "idle", true)).toEqual([]);
  });
  it("keeps the order: a held message keeps later ones behind it", () => {
    expect(readyToSend([{ ...a, held: true }, b], () => "idle", false)).toEqual([]);
    expect(readyToSend([a, { ...b, held: true }], () => "idle", false)).toEqual([a]);
  });
});

describe("sendFollowUp", () => {
  it("takes a sent message off the list and keeps a failed one, marked", async () => {
    const client = new QueryClient();
    const ok = newFollowUp("a", "ok");
    const bad = newFollowUp("a", "bad");
    addFollowUp(ok);
    addFollowUp(bad);
    await sendFollowUp(client, ok);
    post.mockRejectedValueOnce(new Error("busy"));
    expect(await sendFollowUp(client, bad)).toBe(false);
    expect(followUps.get()).toEqual([{ ...bad, held: true, error: "busy" }]);
  });
  it("sends the passage it answers along with it", async () => {
    reply.mockReset().mockResolvedValue({});
    const quote = { message_id: "m1", text: "two versions" };
    const f = newFollowUp("a", "the second", quote);
    addFollowUp(f);
    await sendFollowUp(new QueryClient(), f);
    expect(reply).toHaveBeenCalledWith("a", "the second", quote);
    expect(post).not.toHaveBeenCalled();
    expect(followUps.get()).toEqual([]);
  });
  it("never posts the same message twice at once", async () => {
    const f = newFollowUp("a", "once");
    addFollowUp(f);
    const client = new QueryClient();
    await Promise.all([sendFollowUp(client, f), sendFollowUp(client, f)]);
    expect(post).toHaveBeenCalledTimes(1);
  });
});

describe("watchFollowUps", () => {
  it("posts what waits, in order, once the employee is free", async () => {
    const client = new QueryClient();
    list.mockResolvedValue(person("working"));
    client.setQueryData(queryKeys.teamChatList, person("working"));
    watchFollowUps(client, () => false);
    addFollowUp(newFollowUp("a", "first"));
    const dropped = newFollowUp("a", "dropped");
    addFollowUp(dropped);
    addFollowUp(newFollowUp("a", "second"));
    await new Promise((r) => setTimeout(r, 20));
    expect(post).not.toHaveBeenCalled();
    removeFollowUp(dropped.id);
    list.mockResolvedValue(person("idle"));
    client.setQueryData(queryKeys.teamChatList, person("idle"));
    await vi.waitFor(() => expect(followUps.get()).toEqual([]));
    expect(post.mock.calls).toEqual([["a", "first"], ["a", "second"]]);
  });
});
