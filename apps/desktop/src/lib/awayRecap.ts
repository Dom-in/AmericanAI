/**
 * "While you were away": what happened since the owner last looked at Home,
 * built only from data the app already has (the briefing, finished tasks, open
 * questions and recorded usage). No model call and no estimate: costs are the
 * known ones summed, and uses without a price are counted as unknown. Pure,
 * unit tested.
 */
import type { Briefing, IsoDateTime, TaskBrief, UsageSummary } from "./api";
import type { QuestionView } from "./api-questions";
import { taskTitle } from "./backendText";
import { formatUsd } from "./format";
import { t } from "@/lib/i18n";

/** How long the owner must have been away before the recap shows. */
export const AWAY_MIN_MS = 30 * 60 * 1000;

export type RecapKind = "finished" | "waiting" | "questions" | "spent" | "errors";

export interface RecapLine {
  kind: RecapKind;
  text: string;
  /** The one item's name when the line is about a single item. */
  detail: string | null;
  /** Where to act on it. */
  to: string;
}

/** Usage since: the summary, `"hidden"` when the person may not read usage, `"failed"` when it did not load. */
export type RecapUsage = UsageSummary | "hidden" | "failed";

export interface RecapInput {
  since: IsoDateTime;
  briefing: Briefing;
  finished: TaskBrief[];
  questions: QuestionView[];
  usage: RecapUsage;
}

const after = (at: IsoDateTime | null | undefined, since: number) => !!at && Date.parse(at) >= since;

/** The recap's lines, in the order the owner acts on them. Empty when nothing happened. */
export function awayRecap({ since, briefing: b, finished, questions, usage }: RecapInput): RecapLine[] {
  const from = Date.parse(since);
  const lines: RecapLine[] = [];

  const approvals = b.pending_approvals.filter((a) => after(a.request.created_at, from));
  const reviews = b.reviewing_tasks.filter((x) => after(x.updated_at, from));
  const waiting = approvals.length + reviews.length;
  if (waiting > 0) lines.push({ kind: "waiting", text: t("awayRecap.waiting", { count: waiting }), detail: null, to: "/reviews" });

  const asked = questions.filter((q) => q.status === "open" && after(q.asked_at, from));
  if (asked.length > 0) lines.push({ kind: "questions", text: t("awayRecap.questions", { count: asked.length }), detail: asked.length === 1 ? (asked[0]?.employee_name ?? null) : null, to: "/questions" });

  // A task can be both a work error and a failed task: count it once.
  const problems = new Map<string, string | null>();
  for (const e of b.work_errors) if (after(e.at, from)) problems.set(e.task_id, null);
  for (const x of b.failed_tasks) if (after(x.updated_at, from)) problems.set(x.id, x.title);
  const [problem] = problems;
  if (problem) {
    const [id, title] = problem;
    const one = problems.size === 1;
    lines.push({ kind: "errors", text: t("awayRecap.errors", { count: problems.size }), detail: one && title ? taskTitle(title) : null, to: one ? `/tasks/${id}` : "/tasks" });
  }

  const [first] = finished;
  if (first) {
    const one = finished.length === 1;
    lines.push({ kind: "finished", text: t("awayRecap.finished", { count: finished.length }), detail: one ? taskTitle(first.title) : null, to: one ? `/tasks/${first.id}` : "/tasks" });
  }

  const spent = spentLine(usage);
  if (spent) lines.push(spent);
  // A spending figure that did not load is worth saying only next to something that happened.
  if (usage === "failed" && lines.length > 0) lines.push({ kind: "spent", text: t("awayRecap.spentFailed"), detail: null, to: "/analytics" });
  return lines;
}

function spentLine(usage: RecapUsage): RecapLine | null {
  if (usage === "hidden" || usage === "failed") return null;
  const known = usage.known_cost_usd;
  const unknown = usage.requests_with_unknown_cost;
  let text: string;
  if (known > 0 && unknown > 0) text = t("awayRecap.spentPlusUnknown", { amount: formatUsd(known), count: unknown });
  else if (known > 0) text = t("awayRecap.spent", { amount: formatUsd(known) });
  else if (unknown > 0) text = t("awayRecap.spentUnknown", { count: unknown });
  else return null;
  return { kind: "spent", text, detail: null, to: "/analytics" };
}

/**
 * Which "since" the recap shows after a look: a new away period when the
 * previous look is long enough ago (the earlier start wins while a recap is
 * still shown and not dismissed), otherwise whatever is shown now.
 */
export function nextRecapSince(shown: IsoDateTime | null, previous: IsoDateTime | null, now: Date = new Date()): IsoDateTime | null {
  if (!previous || now.getTime() - Date.parse(previous) < AWAY_MIN_MS) return shown;
  return shown && Date.parse(shown) < Date.parse(previous) ? shown : previous;
}
