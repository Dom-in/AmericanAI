/**
 * What the main assistant says by itself: the fixed English sentences of crates/aai-assistant
 * (service/ when it sent something or could not, follow.rs when it reports back), in the chosen
 * language. Titles, names and what an employee wrote stay as they are. Text that is not one of
 * these sentences is shown as it came.
 */
import type { AssistantMessage } from "./api-assistant";
import { backendLine, backendText, type Waits } from "./backendText";
import { t } from "./i18n";

const TITLE = "\u201c([\\s\\S]+?)\u201d";
/** A company name never holds these quotation marks here, so it cannot swallow the start of another sentence. */
const COMPANY = "([^\u201c\u201d]+?)";
type Rule = [pattern: string, key: string, params: readonly ("company" | "title" | "reason" | "cause" | "count" | "name" | "role")[]];

const RULES: readonly Rule[] = [
  [`${COMPANY} couldn't start planning ${TITLE}: ([\\s\\S]+)`, "noStart", ["company", "title", "reason"]],
  [`The task for ${TITLE} at ${COMPANY} was removed, so I've stopped following it\\.`, "taskRemoved", ["title", "company"]],
  // Before the other sentences about a plan: what follows "failed: " can be anyone's words.
  [`Planning ${TITLE} at ${COMPANY} failed: ([\\s\\S]*)\\. You can try again from the plan\\.`, "planFailed", ["title", "company", "reason"]],
  [`Planning isn't available any more, so I've stopped following the plan for ${TITLE} at ${COMPANY}\\.`, "noPlanning", ["title", "company"]],
  [`Planning ${TITLE} at ${COMPANY} never started\\. Ask me again if you still want it\\.`, "planNever", ["title", "company"]],
  [`The planning session for ${TITLE} at ${COMPANY} was removed, so I've stopped following it\\.`, "planRemoved", ["title", "company"]],
  [`${COMPANY}'s plan for ${TITLE} is ready for your approval\\.`, "planReady", ["company", "title"]],
  [`${COMPANY}'s CEO has (\\d+) questions? before the plan for ${TITLE} can be finished\\.`, "planQuestions", ["company", "count", "title"]],
  [`The plan for ${TITLE} at ${COMPANY} is approved and set up; the work has started\\.`, "planApplied", ["title", "company"]],
  [`The plan for ${TITLE} at ${COMPANY} was rejected, so I've stopped following it\\.`, "planRejected", ["title", "company"]],
  [`Sent to ${COMPANY}: ${TITLE}\\. (.+) \\((.+)\\) has it\\. I'll tell you when it's done\\.`, "sent", ["company", "title", "name", "role"]],
  [`Sent to ${COMPANY}: ${TITLE}\\. Nobody leads .+ yet, so it waits on their board as ready work\\. I'll tell you when it's done\\.`, "sentNobody", ["company", "title"]],
  [`Asked ${COMPANY}: ${TITLE} (.+) \\((.+)\\) has it\\. I'll tell you when the answer comes\\.`, "asked", ["company", "title", "name", "role"]],
  [`Asked ${COMPANY}: ${TITLE} Nobody leads .+ yet, so it waits on their board as ready work\\. I'll tell you when the answer comes\\.`, "askedNobody", ["company", "title"]],
  [`Asked ${COMPANY} to plan: ${TITLE}\\. Their CEO is drafting a plan; I'll tell you when it's ready for your approval\\.`, "askedPlan", ["company", "title"]],
  // service/turn.rs, delegate.rs, action.rs, state.rs: notices, the refusal and answers with nothing to list
  ["I couldn't work out what to do with that, so I haven't sent anything\\.(?: Could you say it another way, and name the company if it's for one\\?)?", "lost", []],
  ["I couldn't reach a model to read that, so nothing was sent anywhere\\. \\(([\\s\\S]+)\\)", "noModel", ["cause"]],
  ["I couldn't send that: (.+) no longer exists\\.", "noSuchCompany", ["company"]],
  ["I couldn't send that to (.+?): ([\\s\\S]+)", "notSent", ["company", "cause"]],
  ["That's yours to do, not something I hand to a company: [\\s\\S]+", "ownerOnly", []],
  ["Nobody is working on anything right now\\.", "nobodyWorks", []],
  ["Nothing is waiting for you\\.", "nothingWaits", []],
  ["Nothing has been finished today yet\\.", "nothingDone", []],
  ["You have no requests in flight\\.", "noRequests", []],
  ["You don't have a company yet\\. Create one and I can send it work\\.", "noCompany", []],
];
const COMPILED = RULES.map(([pattern, key, params]) => [new RegExp(`^${pattern}$`), key, params] as const);
/**
 * A text that starts with a quotation mark is a report about a task (follow.rs), and nothing else.
 * One pattern for all of them: the first "is waiting", "is blocked", "was cancelled" or "failed"
 * after the company decides, so the reason, which an employee may have written, cannot.
 */
const TASK_REPORT = new RegExp(
  `^${TITLE} at ${COMPANY} (?:is (waiting|blocked): ([\\s\\S]*)\\. It may need you\\.|was cancelled \\(([\\s\\S]*)\\), so I've stopped following it\\.|failed: ([\\s\\S]*)\\. You can retry it from the task\\.)$`,
);
const FINISHED = new RegExp(`^${COMPANY} finished ${TITLE}\\.([\\s\\S]*)$`);
const ANSWERED = new RegExp(`^${COMPANY} answered your question ${TITLE}:([\\s\\S]*)$`);

const say = (key: string, params?: Record<string, string>) => t(`assistantReports.${key}`, params);

/**
 * The reason of work that is not waiting. An employee may have written it, so it is translated only
 * when it is exactly one of the app's sentences and no word of it gets lost; otherwise as it came.
 */
function givenReason(raw: string): string {
  const known = backendText(raw);
  return known.detail === null ? known.text : raw;
}

function taskReport(text: string): string | null {
  const m = TASK_REPORT.exec(text);
  if (!m) return null;
  const params = { title: m[1] ?? "", company: m[2] ?? "" };
  if (m[3] === "waiting") return say("waiting", { ...params, reason: backendLine(m[4], "task").replace(/\.$/, "") });
  const key = m[3] ?? (m[5] !== undefined ? "cancelled" : "failed");
  return say(key, { ...params, reason: givenReason(m[4] ?? m[5] ?? m[6] ?? "").replace(/\.$/, "") });
}

function sentence(text: string): string | null {
  for (const [re, key, names] of COMPILED) {
    const m = re.exec(text);
    if (!m) continue;
    const params: Record<string, string> = {};
    names.forEach((name, i) => {
      const value = m[i + 1] ?? "";
      // The sentence around a reason has its own full stop; a cause ends the text.
      // Why no model could be reached is the app's own error; every other reason may hold someone's words.
      if (name === "cause") params.reason = key === "noModel" ? backendLine(value, "run") : givenReason(value);
      else params[name] = name === "reason" ? givenReason(value).replace(/\.$/, "") : value;
    });
    return say(key, params);
  }
  return null;
}

/** The headings follow.rs puts between what the employee wrote. */
function headings(rest: string): string {
  return rest
    .replace(/\n\nWhat changed:(?=\n- )/, () => `\n\n${say("changed")}`)
    .replace(/\n\nThey suggest following up on:(?=\n- )/, () => `\n\n${say("followUp")}`)
    .replace(/\n\nDelivered: (.+)\.$/, (_, names: string) => `\n\n${say("delivered", { names })}`);
}

/** The words to show for a message of the main assistant. Never throws. */
export function assistantText({ kind, body }: Pick<AssistantMessage, "kind" | "body">): string {
  if (kind === "notice" || kind === "refusal" || kind === "answer") return sentence(body) ?? body;
  if (kind !== "report" && kind !== "confirmation") return body;
  if (kind === "report") {
    if (body.startsWith("\u201c")) return taskReport(body) ?? body;
    const finished = FINISHED.exec(body);
    const m = finished ?? ANSWERED.exec(body);
    if (m) return say(finished ? "finished" : "answered", { company: m[1] ?? "", title: m[2] ?? "" }) + headings(m[3] ?? "");
  }
  // delegate.rs with_reason: a second line when a model chose the company.
  const at = kind === "confirmation" ? body.lastIndexOf("\nWhy there: ") : -1;
  const said = sentence(at < 0 ? body : body.slice(0, at));
  if (said === null) return body;
  return at < 0 ? said : `${said}\n${say("why", { reason: body.slice(at + "\nWhy there: ".length) })}`;
}

/** state.rs: the short line under a piece of work. "in progress" and the like repeat the status mark. */
const DETAILS: readonly [RegExp, string, ("name" | "count")?][] = [
  [/^(.+?) is on it, /, "working", "name"],
  [/^(.+) is working on it$/, "working", "name"],
  [/^(.+) is reviewing it$/, "reviewing", "name"],
  [/^(.+) is testing it$/, "testing", "name"],
  [/^(.+) has it, not started yet$/, "has", "name"],
  [/^assigned, not started yet$/, "assigned"],
  [/^nobody assigned, /, "nobody"],
  [/^done by (.+)$/, "doneBy", "name"],
  [/^(\d+) questions? for you$/, "questions", "count"],
  [/^plan (?:waiting for your OK|ready for your approval)$/, "planOk"],
  [/^waiting for your OK to send$/, "sendOk"],
  [/^no longer on the board$/, "gone"],
  [/^waiting for someone to pick it up$/, "pickUp"],
  [/^answered$/, "answeredShort"],
  [/^on hold$/, "hold"],
  [/^planning did not start$/, "planNot"],
  [/^planning is starting$/, "planStarting"],
  [/^planning session removed$/, "planGone"],
  [/^the CEO is drafting a plan$/, "drafting"],
  [/^approved, being set up$/, "settingUp"],
];
const STATES: Record<string, string> = { done: "done", cancelled: "cancelled", rejected: "plan_rejected", "approved and set up": "plan_applied", "in progress": "in_progress" };

/** Why work waits, is blocked or failed: the reason after "waiting: ", or null when the line is something else. */
export function assistantReason(detail: string | null | undefined): { text: string; waits: Waits | undefined } | null {
  const m = /^(waiting|blocked|failed|planning failed): ([\s\S]+)$/.exec(detail ?? "");
  return m ? { text: m[2] ?? "", waits: m[1] === "waiting" ? "task" : undefined } : null;
}

/** The short line in one piece, in the chosen language. */
export function assistantDetail(detail: string): string {
  const reason = assistantReason(detail);
  if (reason) return reason.waits ? backendLine(reason.text, reason.waits) : givenReason(reason.text);
  if (Object.hasOwn(STATES, detail)) return t(`assistant.state.${STATES[detail]}`);
  for (const [re, key, param] of DETAILS) {
    const m = re.exec(detail);
    if (m) return say(key, param ? { [param]: m[1] ?? "" } : undefined);
  }
  return backendLine(detail);
}
