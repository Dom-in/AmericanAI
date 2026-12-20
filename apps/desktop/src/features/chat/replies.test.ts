import { describe, expect, it } from "vitest";
import type { RunSummary } from "@/lib/api";
import type { ChatDelivery, ChatMessage, ChatPage, ChatReply, ChatReplyUsage } from "@/lib/api-chat";
import { deliveriesOf, endedSilently, heldOf, joinDraft, onItsWay, repliesOf, tokensOf, withoutPlainAnswers } from "./replies";

const msg = (id: string, type: "owner" | "employee", at: string) => ({ id, author: { type }, created_at: at }) as ChatMessage;
const del = (message_id: string, state: ChatDelivery["state"], over: Partial<ChatDelivery> = {}): ChatDelivery => ({ message_id, state, reason: null, needs: null, task_id: null, run_id: null, reply_id: null, ...over });
const rep = (id: string, over: Partial<ChatReply> = {}): ChatReply => ({ id, state: "done", reason: null, message_id: null, run_id: null, tools: [], started_at: "2026-12-20T10:00:00Z", ended_at: "2026-12-20T10:01:00Z", ...over }) as ChatReply;
const page = (deliveries: ChatDelivery[], replies: ChatReply[]) => ({ deliveries, replies }) as ChatPage;
const map = (...d: ChatDelivery[]) => deliveriesOf([page(d, [])]);

describe("joinDraft", () => {
  it("shows the overlap of page and live text once", () => {
    expect(joinDraft("Hello wor", "lo world")).toBe("Hello world");
    expect(joinDraft("Hello", "Hello there")).toBe("Hello there");
    expect(joinDraft("Hello there", "there")).toBe("Hello there");
  });
  it("adds text that comes after the page", () => {
    expect(joinDraft("Hello", " you")).toBe("Hello you");
    expect(joinDraft("", "Hi")).toBe("Hi");
    expect(joinDraft("Hi", "")).toBe("Hi");
  });
});

describe("pages", () => {
  it("believes the newer page", () => {
    const pages = [page([del("a", "read")], [rep("r", { state: "done" })]), page([del("a", "waiting")], [rep("r", { state: "working" }), rep("old", { started_at: "2026-12-20T09:00:00Z" })])];
    expect(deliveriesOf(pages).get("a")?.state).toBe("read");
    expect(repliesOf(pages).map((r) => `${r.id}:${r.state}`)).toEqual(["old:done", "r:done"]);
    expect(repliesOf(undefined)).toEqual([]);
  });
});

describe("held messages", () => {
  it("names the one thing the owner has to do first", () => {
    expect(heldOf(map(del("a", "held", { reason: "x" }), del("b", "held", { needs: "allow", reason: "y" })))).toEqual({ needs: "allow", reason: "y" });
    expect(heldOf(map(del("a", "held", { reason: "stopped" })))).toEqual({ needs: null, reason: "stopped" });
    expect(heldOf(map(del("a", "waiting"), del("b", "read")))).toBeNull();
  });
});

describe("onItsWay", () => {
  const mine = msg("a", "owner", "2026-12-20T10:00:00Z");
  it("speaks only about the owner's last message while it is unread", () => {
    expect(onItsWay([mine], map(del("a", "next_step")))?.state).toBe("next_step");
    expect(onItsWay([mine], map(del("a", "read")))).toBeNull();
    expect(onItsWay([mine], map(del("a", "held")))).toBeNull();
    expect(onItsWay([mine, msg("b", "employee", "2026-12-20T10:02:00Z")], map(del("a", "waiting")))).toBeNull();
  });
});

describe("endedSilently", () => {
  const mine = msg("a", "owner", "2026-12-20T10:00:00Z");
  it("reports an answer that never came", () => {
    expect(endedSilently([mine], [rep("r", { state: "stopped" })])?.id).toBe("r");
    expect(endedSilently([mine], [rep("r", { state: "working", ended_at: null })])).toBeNull();
    expect(endedSilently([mine], [rep("r", { message_id: "m" })])).toBeNull();
  });
  it("is quiet once somebody writes again", () => {
    expect(endedSilently([mine, msg("b", "owner", "2026-12-20T10:05:00Z")], [rep("r", { state: "stopped" })])).toBeNull();
  });
});

describe("runs and usage", () => {
  it("leaves out runs that only wrote the answer", () => {
    const runs = [{ id: "1" }, { id: "2" }, { id: "3" }] as RunSummary[];
    const replies = [rep("a", { run_id: "1", message_id: "m" }), rep("b", { run_id: "2", message_id: "n", tools: [{ tool: "fs.read", calls: 1, not_succeeded: 0 }] })];
    expect(withoutPlainAnswers(runs, replies).map((r) => r.id)).toEqual(["2", "3"]);
  });
  it("counts text read from cache as read, and never fills in missing numbers", () => {
    const u = { input_tokens: 5, output_tokens: 7, cache_read_tokens: 100, cache_write_tokens: null } as ChatReplyUsage;
    expect(tokensOf(u)).toEqual({ read: 105, wrote: 7 });
    expect(tokensOf({ ...u, output_tokens: null })).toBeNull();
  });
});
