// The run transcript as a reading flow: each model step with its text and
// its tool calls (each call paired with its result and execution record),
// and runs of identical one-call steps folded into one group. Pure.

import type { ContentPart, Role, ToolExecution } from "./api";

export type Density = "summary" | "normal" | "full";
export const DENSITIES: readonly Density[] = ["summary", "normal", "full"];

export interface ToolItem {
  id: string;
  name: string;
  arguments: unknown;
  /** The result the model was given, when one was recorded. */
  result: { content: string; is_error: boolean } | null;
  execution: ToolExecution | null;
}

export interface StepItem {
  kind: "step";
  /** Index of the assistant message in the transcript. */
  index: number;
  step: number;
  /** Text and image parts, in order. */
  parts: ContentPart[];
  tools: ToolItem[];
}

export interface MessageItem {
  kind: "message";
  index: number;
  role: Role;
  parts: ContentPart[];
}

/** Consecutive steps that each only made one call to the same tool. */
export interface GroupItem {
  kind: "group";
  tool: string;
  steps: StepItem[];
}

export type FlowItem = StepItem | MessageItem | GroupItem;

type Msg = { role: Role; content: ContentPart[] };

/** Build the flow. Tool results are attached to their calls; a result whose call is not in the transcript stays a message. */
export function buildFlow(transcript: readonly Msg[], executions: readonly ToolExecution[]): FlowItem[] {
  const results = new Map<string, { content: string; is_error: boolean }>();
  const called = new Set<string>();
  for (const m of transcript)
    for (const p of m.content) {
      if (p.type === "tool_result") results.set(p.call_id, { content: p.content, is_error: p.is_error });
      if (p.type === "tool_call") called.add(p.id);
    }
  const execs = new Map(executions.map((e) => [e.call_id, e]));

  const items: FlowItem[] = [];
  let step = 0;
  transcript.forEach((m, index) => {
    if (m.role === "assistant") {
      step += 1;
      const parts = m.content.filter((p) => p.type === "text" || p.type === "image");
      const tools = m.content.flatMap((p): ToolItem[] =>
        p.type === "tool_call" ? [{ id: p.id, name: p.name, arguments: p.arguments, result: results.get(p.id) ?? null, execution: execs.get(p.id) ?? null }] : [],
      );
      items.push({ kind: "step", index, step, parts, tools });
      return;
    }
    // Results of known calls are shown with their call; anything else stays.
    const parts = m.content.filter((p) => !(p.type === "tool_result" && called.has(p.call_id)));
    if (parts.length > 0) items.push({ kind: "message", index, role: m.role, parts });
  });
  return groupRepeats(items);
}

const soleTool = (i: FlowItem): string | null =>
  i.kind === "step" && i.tools.length === 1 && i.parts.every((p) => p.type === "text" && p.text.trim() === "") ? i.tools[0]!.name : null;

/** Fold two or more consecutive one-call steps of the same tool into a group. */
export function groupRepeats(items: readonly FlowItem[]): FlowItem[] {
  const out: FlowItem[] = [];
  let i = 0;
  while (i < items.length) {
    const tool = soleTool(items[i]!);
    let j = i + 1;
    while (tool !== null && j < items.length && soleTool(items[j]!) === tool) j += 1;
    if (tool !== null && j - i >= 2) {
      out.push({ kind: "group", tool, steps: items.slice(i, j) as StepItem[] });
    } else {
      out.push(items[i]!);
      j = i + 1;
    }
    i = j;
  }
  return out;
}

export type ToolState = "ok" | "error" | "held" | "running" | "cancelled" | "unknown";

/** What happened to a call, from its execution record first, then its result. */
export function toolState(t: Pick<ToolItem, "result" | "execution">): ToolState {
  switch (t.execution?.status) {
    case "awaiting_approval":
      return "held";
    case "started":
      return "running";
    case "cancelled":
      return "cancelled";
    case "uncertain":
      return "unknown";
    case "failed":
      return "error";
    case "succeeded":
      return t.result?.is_error ? "error" : "ok";
  }
  if (t.result) return t.result.is_error ? "error" : "ok";
  return "unknown";
}

/** The path, URL or command a call names, for its one-line summary. */
export function callTarget(args: unknown): string | null {
  if (!args || typeof args !== "object" || Array.isArray(args)) return null;
  const o = args as Record<string, unknown>;
  for (const k of ["path", "file_path", "file", "url", "command", "query"]) {
    const v = o[k];
    if (typeof v === "string" && v.trim() !== "") return v.trim();
  }
  return null;
}

/** How long a call took, from its execution record; `null` when not finished or not recorded. */
export function toolMs(t: Pick<ToolItem, "execution">): number | null {
  const e = t.execution;
  if (!e || !e.finished_at) return null;
  return Math.max(0, Date.parse(e.finished_at) - Date.parse(e.started_at));
}

const DENSITY_KEY = "aai.runDensity";

export function loadDensity(storage: Pick<Storage, "getItem"> | undefined = globalThis.localStorage): Density {
  const v = storage?.getItem(DENSITY_KEY);
  return v === "summary" || v === "full" ? v : "normal";
}

export function saveDensity(d: Density, storage: Pick<Storage, "setItem"> | undefined = globalThis.localStorage): void {
  storage?.setItem(DENSITY_KEY, d);
}

/** Elapsed time of a run from its recorded start to its end, or to `now` while it is not finished. */
export function elapsedMs(run: { created_at: string; finished_at: string | null }, now: number): number {
  const end = run.finished_at ? Date.parse(run.finished_at) : now;
  return Math.max(0, end - Date.parse(run.created_at));
}
