/** Wording of what was learned. Pure, so it is unit tested. */
import { TASK_CATEGORIES } from "./api";
import type { BestFor, Effort, FailureItem, LearnedItem, LearnedRule, Measure } from "./api-learned";
import { formatCompact, formatUsd } from "./format";
import { t } from "./i18n";
import { formatDuration } from "./work";

/** Lessons the app wrote itself: shown in the owner's language until the owner changes the words. */
const OWN_WORDS: ReadonlySet<LearnedRule> = new Set(["step_limit", "loop_breaker", "tool_failing", "answer_cut_off"]);

/** What was learned, in plain words. */
export function lessonText(item: Pick<LearnedItem, "rule" | "tool" | "text" | "edited">): string {
  if (item.edited || !OWN_WORDS.has(item.rule)) return item.text;
  return t(`learned.lesson.${item.rule}`, { tool: item.tool ?? "" });
}

/** Why the work went wrong, or where a lesson came from. */
export function reasonText(rule: LearnedRule, tool: string | null): string {
  return t(`learned.reason.${rule}`, { tool: tool ?? "" });
}

/** The tool a failure was put down to. */
export function failureTool(f: Pick<FailureItem, "rule" | "facts">): string | null {
  return f.rule === "tool_failing" ? f.facts.worst_tool : null;
}

/** Whether it helped, in one sentence. Never more than the numbers say. */
export function verdictText(m: Measure | null, rule?: LearnedRule): string {
  if (!m) return t(rule === "corrected" ? "learned.notMeasuredChat" : "learned.notMeasured");
  if (m.verdict === "not_enough_data") {
    return m.after.tasks < m.needed ? t("learned.tooEarly", { done: m.after.tasks, needed: m.needed }) : t("learned.unclear");
  }
  return t(m.verdict === "helped" ? "learned.helped" : "learned.didNotHelp");
}

/** The numbers behind it, or `null` before there is any later work. */
export function numbersText(m: Measure | null): string | null {
  if (!m || m.after.tasks === 0) return null;
  return t("learned.numbers", { before: m.before.with_problem, beforeAll: m.before.tasks, after: m.after.with_problem, afterAll: m.after.tasks });
}

/** A kind of work in words: a known category in the owner's language, else as the plan named it. */
export function workKind(kind: string): string {
  return (TASK_CATEGORIES as readonly string[]).includes(kind) ? t(`tasks.category.${kind}`) : kind;
}

/** What the comparison allows to be said. */
export function bestText(b: BestFor): string {
  if (b.verdict === "first") return t("learned.best.first", { name: b.options[0]?.name ?? "" });
  return b.verdict === "no_clear_difference" ? t("learned.best.noDifference") : t("learned.best.notEnough", { needed: b.needed });
}

/** What a usual task took, in one line. A figure that was not recorded is said to be unknown, never left out. */
export function effortText(e: Effort): string {
  const time = e.seconds === null ? t("learned.best.timeUnknown") : formatDuration(e.seconds);
  const tokens = e.tokens === null ? t("learned.best.tokensUnknown") : t("learned.best.tokens", { count: e.tokens, tokens: formatCompact(e.tokens) });
  const cost = e.cost_usd === null ? t("learned.best.costUnknown") : formatUsd(e.cost_usd);
  return t("learned.best.usual", { figures: [time, tokens, cost].join(" · ") });
}

export interface LearnedGroups {
  /** Something only the owner can do, not done yet. */
  todo: LearnedItem[];
  inUse: LearnedItem[];
  out: LearnedItem[];
}

export function groupLearned(items: readonly LearnedItem[]): LearnedGroups {
  const used = (i: LearnedItem) => i.state === "trying" || i.state === "kept";
  const todo = (i: LearnedItem) => i.kind === "advice" && i.state === "trying";
  return { todo: items.filter(todo), inUse: items.filter((i) => used(i) && !todo(i)), out: items.filter((i) => !used(i)) };
}
