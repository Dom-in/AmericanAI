import { describe, expect, it } from "vitest";
import type { ProgressNotes, RunSummary, ToolExecution } from "@/lib/api";
import type { ChatMessage } from "@/lib/api-chat";
import type { ThreadItem } from "./thread";
import { awaitsAnswer, callText, currentCall, helpersOf, planOf, questionState, targetOf, taskOf, verbOf, withRuns } from "./work";

const call = (tool: string, args: unknown, status: ToolExecution["status"] = "succeeded"): ToolExecution => ({ run_id: "r", call_id: "c", tool, arguments: args, effect: "read", status, result: null, started_at: "", finished_at: null });
const notes = (completed: string[], pending: string[]): ProgressNotes => ({ completed, pending, decisions: [], findings: [], files_modified: [], blockers: [], next_action: null });
const run = (id: string, at: string): RunSummary => ({ id, finished_at: at, updated_at: at }) as RunSummary;
const m = (seq: number, type: "owner" | "employee", at: string, over: Partial<ChatMessage> = {}): ChatMessage =>
  ({ id: `m${seq}`, seq, author: type === "owner" ? { type } : { type, id: "e" }, kind: "chat", payload: { kind: "chat" }, references: { tasks: [], mentions: [], messages: [] }, created_at: at, ...over }) as ChatMessage;
const item = (x: ChatMessage): ThreadItem => ({ type: "message", key: x.id, message: x, first: true, last: true });

describe("tool calls in words", () => {
  it("knows both spellings of a tool and falls back to its name", () => {
    expect(verbOf("fs.read")).toBe("read");
    expect(verbOf("fs_read")).toBe("read");
    expect(verbOf("git.push")).toBe("git");
    expect(callText(call("acme_thing", {}))).toContain("acme_thing");
  });
  it("names the file, not the whole path, and shortens long text", () => {
    expect(callText(call("fs.read", { path: "docs\\plans/launch.md" }, "started"))).toBe("Reading launch.md");
    expect(callText(call("fs.read", { path: "docs/launch.md" }))).toBe("Read launch.md");
    expect(callText(call("fs.read", {}))).toBe("Looked at files");
    expect(targetOf({ command: "x".repeat(200) })?.length).toBe(80);
    expect(targetOf("text")).toBeNull();
  });
  it("has a current call only while one is running", () => {
    expect(currentCall([call("a", {}), call("b", {}, "started")])?.tool).toBe("b");
    expect(currentCall([call("b", {})])).toBeNull();
    expect(currentCall([])).toBeNull();
  });
});

describe("planOf", () => {
  it("counts recorded steps and never counts one twice", () => {
    expect(planOf(notes(["a", "b"], ["b", "c"]))).toEqual({ done: 1, steps: [{ text: "a", done: true }, { text: "b", done: false }, { text: "c", done: false }] });
  });
  it("shows no plan when nothing is left to do or written down", () => {
    expect(planOf(notes(["a"], []))).toBeNull();
    expect(planOf(notes([], []))).toBeNull();
  });
});

describe("withRuns", () => {
  const items: ThreadItem[] = [{ type: "time", key: "t1", at: "2026-12-20T10:00:00Z" }, item(m(1, "owner", "2026-12-20T10:00:00Z")), { type: "time", key: "t2", at: "2026-12-20T12:00:00Z" }, { type: "new", key: "new" }, item(m(2, "employee", "2026-12-20T12:00:00Z"))];
  const keys = (runs: RunSummary[], older = false) => withRuns(items, runs, older).map((x) => x.key);
  it("puts a run before the separator of the next message", () => {
    expect(keys([run("b", "2026-12-20T13:00:00Z"), run("a", "2026-12-20T11:00:00Z")])).toEqual(["t1", "m1", "run:a", "t2", "new", "m2", "run:b"]);
  });
  it("holds back runs from before the loaded messages", () => {
    expect(keys([run("old", "2026-12-19T00:00:00Z")], true)).not.toContain("run:old");
    expect(keys([run("old", "2026-12-19T00:00:00Z")])[0]).toBe("run:old");
    expect(withRuns([], [run("a", "2026-12-19T00:00:00Z")], false)).toHaveLength(1);
  });
});

describe("questions, helpers and tasks", () => {
  const q = m(5, "employee", "", { kind: "question", payload: { kind: "question", data: { question: "?", blocking: true, addressed_to: { type: "owner" }, task: "t9" } } });
  it("is answered once the owner writes after it", () => {
    expect(questionState(q, [q])).toEqual({ blocking: true, answered: false });
    expect(questionState(q, [m(1, "owner", ""), q])?.answered).toBe(false);
    expect(questionState(q, [q, m(6, "owner", "")])?.answered).toBe(true);
  });
  it("waits for an answer only while a question is open", () => {
    expect(awaitsAnswer([q])).toBe(true);
    expect(awaitsAnswer([q, m(6, "owner", "")])).toBe(false);
    expect(awaitsAnswer([m(1, "employee", "")])).toBe(false);
  });
  it("leaves questions to colleagues alone", () => {
    const other = { ...q, payload: { kind: "question" as const, data: { addressed_to: { type: "employee", id: "x" } } } };
    expect(questionState(other, [])).toBeNull();
    expect(questionState(m(1, "employee", ""), [])).toBeNull();
  });
  it("finds the task a message is about", () => {
    expect(taskOf(q)).toBe("t9");
    expect(taskOf(m(1, "employee", ""))).toBeNull();
  });
  it("lists colleagues with their part, done or not", () => {
    const sub = (id: string, assignee: string | null, status: "completed" | "in_progress") => ({ id, title: id, assignee, status });
    expect(helpersOf([sub("a", "x", "completed"), sub("b", "me", "in_progress"), sub("c", null, "in_progress"), sub("d", "y", "in_progress")], "me").map((h) => [h.employeeId, h.done])).toEqual([["x", true], ["y", false]]);
  });
});
