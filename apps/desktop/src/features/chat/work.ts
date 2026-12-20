/**
 * An employee's work as it shows inside the chat: recorded tool calls in plain words, the plan
 * they keep, and how a run ended. Everything comes from run records; nothing is estimated.
 * No JSX; unit tested in `work.test.ts`.
 */
import type { ProgressNotes, RunSummary, TaskStatus, ToolExecution } from "@/lib/api";
import type { ChatMessage } from "@/lib/api-chat";
import { t } from "@/lib/i18n";
import { TERMINAL_TASK_STATUSES } from "@/lib/work";
import type { ThreadItem } from "./thread";

/** What a tool does, in the words of someone who has never heard of tools. */
const VERBS: readonly (readonly [RegExp, string])[] = [
  [/^(fs_(read|list|search)|code_(read|search)|re_|sys_inspect)/, "read"],
  [/^(fs_(write|edit)|docs_write)/, "write"],
  [/^fs_move/, "move"],
  [/^fs_delete/, "delete"],
  [/^tests?_/, "test"],
  [/^(shell_|build_)/, "command"],
  [/^web_search/, "search"],
  [/^(web_fetch|http_|browser)/, "web"],
  [/^git/, "git"],
  [/^(task_|employee_assign)/, "task"],
  [/^(message_|owner_ask)/, "message"],
  [/^memory_/, "memory"],
  [/^(record_progress|plan_|report_)/, "note"],
];

export function verbOf(tool: string): string {
  const name = tool.replace(/\./g, "_").toLowerCase();
  return VERBS.find(([re]) => re.test(name))?.[1] ?? "other";
}

const TARGET_KEYS = ["path", "file", "from", "url", "query", "pattern", "title", "command", "program", "name", "topic"] as const;

/** What the call was about: a file name, address, search or title, as one short line. */
export function targetOf(args: unknown): string | null {
  if (typeof args !== "object" || args === null) return null;
  const all = args as Record<string, unknown>;
  for (const key of TARGET_KEYS) {
    const value = all[key];
    if (typeof value !== "string" || value.trim() === "") continue;
    const line = value.replace(/\s+/g, " ").trim();
    const short = key === "path" || key === "file" || key === "from" ? (line.split(/[\\/]/).filter(Boolean).pop() ?? line) : line;
    return short.length > 80 ? `${short.slice(0, 79)}…` : short;
  }
  return null;
}

/** "Reading launch-brief.md" while it runs, "Read launch-brief.md" after. */
export function callText(e: Pick<ToolExecution, "tool" | "arguments" | "status">): string {
  const verb = verbOf(e.tool);
  const target = targetOf(e.arguments);
  const tense = e.status === "started" ? "now" : "done";
  if (verb === "other") return t(`chat.tool.other.${tense}`, { what: e.tool });
  return target ? t(`chat.tool.${verb}.${tense}`, { what: target }) : t(`chat.tool.${verb}.plain`);
}

export function currentCall(executions: readonly ToolExecution[]): ToolExecution | null {
  const last = executions[executions.length - 1];
  return last?.status === "started" ? last : null;
}

export interface PlanView {
  steps: { text: string; done: boolean }[];
  done: number;
}

/** The plan as the employee records it. Null until they have written down what is left to do. */
export function planOf(notes: ProgressNotes): PlanView | null {
  if (notes.pending.length === 0) return null;
  const left = new Set(notes.pending);
  const finished = notes.completed.filter((s) => !left.has(s));
  return { steps: [...finished.map((text) => ({ text, done: true })), ...notes.pending.map((text) => ({ text, done: false }))], done: finished.length };
}

/** When a finished run ended. */
export const endedAt = (r: RunSummary): string => r.finished_at ?? r.updated_at;

export type ThreadEntry = ThreadItem | { type: "run"; key: string; run: RunSummary };

/**
 * Puts finished runs where they ended between the messages. Runs older than the loaded
 * messages wait until those are loaded, so none shows out of place.
 */
export function withRuns(items: readonly ThreadItem[], runs: readonly RunSummary[], olderExists: boolean): ThreadEntry[] {
  const timeAt = (i: number): string | null => {
    const item = items[i];
    if (!item) return null;
    return item.type === "message" ? item.message.created_at : item.type === "time" ? item.at : timeAt(i + 1);
  };
  const oldest = timeAt(0);
  const waiting = runs
    .filter((r) => !(olderExists && oldest !== null && Date.parse(endedAt(r)) < Date.parse(oldest)))
    .sort((a, b) => Date.parse(endedAt(a)) - Date.parse(endedAt(b)));
  const out: ThreadEntry[] = [];
  let next = 0;
  items.forEach((item, i) => {
    const at = Date.parse(timeAt(i) ?? "");
    for (let r = waiting[next]; r && Date.parse(endedAt(r)) < at; r = waiting[next]) {
      out.push({ type: "run", key: `run:${r.id}`, run: r });
      next += 1;
    }
    out.push(item);
  });
  for (const r of waiting.slice(next)) out.push({ type: "run", key: `run:${r.id}`, run: r });
  return out;
}

export interface Helper {
  taskId: string;
  title: string;
  employeeId: string;
  done: boolean;
  status: TaskStatus;
}

/** Colleagues who were handed part of a task. Parts without a person are left out. */
export function helpersOf(subtasks: readonly { id: string; title: string; status: TaskStatus; assignee: string | null }[], self: string): Helper[] {
  return subtasks.flatMap((s) => (s.assignee && s.assignee !== self ? [{ taskId: s.id, title: s.title, employeeId: s.assignee, done: TERMINAL_TASK_STATUSES.includes(s.status), status: s.status }] : []));
}

export interface QuestionState {
  /** They said they cannot go on without an answer. */
  blocking: boolean;
  answered: boolean;
}

/** The state of a question put to the owner; null for anything else. */
export function questionState(m: ChatMessage, messages: readonly ChatMessage[]): QuestionState | null {
  if (m.kind !== "question" || m.author.type !== "employee") return null;
  const data = (typeof m.payload.data === "object" && m.payload.data !== null ? m.payload.data : {}) as { blocking?: unknown; addressed_to?: { type?: unknown } | null };
  if (data.addressed_to && data.addressed_to.type !== "owner") return null;
  return { blocking: data.blocking === true, answered: messages.some((x) => x.seq > m.seq && x.author.type === "owner") };
}

/** Whether a question still waits for the owner, so their next message is the answer. */
export const awaitsAnswer = (messages: readonly ChatMessage[]): boolean => messages.some((m) => questionState(m, messages)?.answered === false);

/** The task a message is about, when it names one. */
export function taskOf(m: ChatMessage): string | null {
  const data = m.payload.data;
  const task = typeof data === "object" && data !== null ? (data as { task?: unknown }).task : null;
  return typeof task === "string" ? task : (m.references.tasks[0] ?? null);
}
