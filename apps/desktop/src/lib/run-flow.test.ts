import { describe, expect, it } from "vitest";
import type { ContentPart, Role, ToolExecution } from "./api";
import { buildFlow, callTarget, elapsedMs, loadDensity, toolMs, toolState, type GroupItem, type StepItem } from "./run-flow";

const call = (id: string, name = "read_file", args: unknown = { path: `${id}.rs` }): ContentPart => ({ type: "tool_call", id, name, arguments: args });
const res = (id: string, is_error = false): ContentPart => ({ type: "tool_result", call_id: id, content: "out", is_error });
const msg = (role: Role, ...content: ContentPart[]) => ({ role, content });
const exec = (call_id: string, status: ToolExecution["status"], finished: string | null = "2026-12-20T10:00:01.500Z"): ToolExecution => ({
  run_id: "r",
  call_id,
  tool: "read_file",
  arguments: {},
  effect: "read",
  status,
  result: null,
  started_at: "2026-12-20T10:00:00Z",
  finished_at: finished,
});

describe("buildFlow", () => {
  it("pairs each call with its result and execution, and hides the paired results", () => {
    const flow = buildFlow(
      [msg("user", { type: "text", text: "go" }), msg("assistant", { type: "text", text: "Reading" }, call("c1")), msg("tool", res("c1", true))],
      [exec("c1", "failed")],
    );
    expect(flow.map((i) => i.kind)).toEqual(["message", "step"]);
    const step = flow[1] as StepItem;
    expect(step.step).toBe(1);
    expect(step.tools[0]!.result).toEqual({ content: "out", is_error: true });
    expect(step.tools[0]!.execution?.status).toBe("failed");
  });

  it("folds two or more one-call steps of the same tool into a group", () => {
    const flow = buildFlow(
      [
        msg("user", { type: "text", text: "go" }),
        msg("assistant", call("a")),
        msg("tool", res("a")),
        msg("assistant", call("b")),
        msg("tool", res("b")),
        msg("assistant", call("c")),
        msg("tool", res("c")),
        msg("assistant", call("d", "write_file")),
        msg("tool", res("d")),
        msg("assistant", { type: "text", text: "Done" }),
      ],
      [],
    );
    expect(flow.map((i) => i.kind)).toEqual(["message", "group", "step", "step"]);
    const g = flow[1] as GroupItem;
    expect(g.tool).toBe("read_file");
    expect(g.steps.map((s) => s.step)).toEqual([1, 2, 3]);
  });

  it("does not group a step that also says something", () => {
    const flow = buildFlow([msg("assistant", call("a")), msg("assistant", { type: "text", text: "Why" }, call("b"))], []);
    expect(flow.map((i) => i.kind)).toEqual(["step", "step"]);
  });

  it("keeps a result whose call is not in the transcript", () => {
    const flow = buildFlow([msg("tool", res("gone"))], []);
    expect(flow).toHaveLength(1);
    expect(flow[0]!.kind).toBe("message");
  });
});

describe("tool facts", () => {
  it("reads the state from the execution record first", () => {
    expect(toolState({ result: null, execution: exec("x", "awaiting_approval") })).toBe("held");
    expect(toolState({ result: { content: "", is_error: true }, execution: exec("x", "succeeded") })).toBe("error");
    expect(toolState({ result: { content: "", is_error: false }, execution: null })).toBe("ok");
    expect(toolState({ result: null, execution: null })).toBe("unknown");
  });

  it("names a target and a duration only when recorded", () => {
    expect(callTarget({ path: "a.rs" })).toBe("a.rs");
    expect(callTarget({ command: "cargo test" })).toBe("cargo test");
    expect(callTarget({ text: "x" })).toBeNull();
    expect(callTarget("x")).toBeNull();
    expect(toolMs({ execution: exec("x", "succeeded") })).toBe(1500);
    expect(toolMs({ execution: exec("x", "started", null) })).toBeNull();
  });

  it("measures elapsed time from recorded times", () => {
    expect(elapsedMs({ created_at: "2026-12-20T10:00:00Z", finished_at: "2026-12-20T10:01:00Z" }, 0)).toBe(60_000);
    expect(elapsedMs({ created_at: "2026-12-20T10:00:00Z", finished_at: null }, Date.parse("2026-12-20T10:00:05Z"))).toBe(5000);
  });

  it("falls back to the normal density", () => {
    expect(loadDensity({ getItem: () => "full" })).toBe("full");
    expect(loadDensity({ getItem: () => "bogus" })).toBe("normal");
    expect(loadDensity(undefined)).toBe("normal");
  });
});
