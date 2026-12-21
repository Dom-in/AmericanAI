/**
 * What the main assistant says by itself: the fixed English sentences of crates/aai-assistant
 * (service/ when it sent something or could not, follow.rs when it reports back), in the chosen
 * language. Titles, names and what an employee wrote stay as they are. Text that is not one of
 * these sentences is shown as it came.
 */
import type { AssistantMessage } from "./api-assistant";
import { backendLine } from "./backendText";
import { t } from "./i18n";

const TITLE = "\u201c([\\s\\S]+?)\u201d";
type Rule = [pattern: string, key: string, params: readonly ("company" | "title" | "reason" | "cause" | "count" | "name" | "role")[]];

const RULES: readonly Rule[] = [
  [`(.+?) couldn't start planning ${TITLE}: ([\\s\\S]+)`, "noStart", ["company", "title", "reason"]],
  [`The task for ${TITLE} at (.+) was removed, so I've stopped following it\\.`, "taskRemoved", ["title", "company"]],
  [`${TITLE} at (.+?) was cancelled \\(([\\s\\S]*)\\), so I've stopped following it\\.`, "cancelled", ["title", "company", "reason"]],
  [`${TITLE} at (.+?) failed: ([\\s\\S]*)\\. You can retry it from the task\\.`, "failed", ["title", "company", "reason"]],
  [`${TITLE} at (.+?) is waiting: ([\\s\\S]*)\\. It may need you\\.`, "waiting", ["title", "company", "reason"]],
  [`${TITLE} at (.+?) is blocked: ([\\s\\S]*)\\. It may need you\\.`, "blocked", ["title", "company", "reason"]],
  [`Planning isn't available any more, so I've stopped following the plan for ${TITLE} at (.+)\\.`, "noPlanning", ["title", "company"]],
  [`Planning ${TITLE} at (.+) never started\\. Ask me again if you still want it\\.`, "planNever", ["title", "company"]],
  [`The planning session for ${TITLE} at (.+) was removed, so I've stopped following it\\.`, "planRemoved", ["title", "company"]],
  [`(.+?)'s plan for ${TITLE} is ready for your approval\\.`, "planReady", ["company", "title"]],
  [`(.+?)'s CEO has (\\d+) questions? before the plan for ${TITLE} can be finished\\.`, "planQuestions", ["company", "count", "title"]],
  [`The plan for ${TITLE} at (.+) is approved and set up; the work has started\\.`, "planApplied", ["title", "company"]],
  [`The plan for ${TITLE} at (.+) was rejected, so I've stopped following it\\.`, "planRejected", ["title", "company"]],
  [`Planning ${TITLE} at (.+?) failed: ([\\s\\S]*)\\. You can try again from the plan\\.`, "planFailed", ["title", "company", "reason"]],
  [`Sent to (.+?): ${TITLE}\\. (.+) \\((.+)\\) has it\\. I'll tell you when it's done\\.`, "sent", ["company", "title", "name", "role"]],
  [`Sent to (.+?): ${TITLE}\\. Nobody leads .+ yet, so it waits on their board as ready work\\. I'll tell you when it's done\\.`, "sentNobody", ["company", "title"]],
  [`Asked (.+?): ${TITLE} (.+) \\((.+)\\) has it\\. I'll tell you when the answer comes\\.`, "asked", ["company", "title", "name", "role"]],
  [`Asked (.+?): ${TITLE} Nobody leads .+ yet, so it waits on their board as ready work\\. I'll tell you when the answer comes\\.`, "askedNobody", ["company", "title"]],
  [`Asked (.+?) to plan: ${TITLE}\\. Their CEO is drafting a plan; I'll tell you when it's ready for your approval\\.`, "askedPlan", ["company", "title"]],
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
const FINISHED = new RegExp(`^(.+?) finished ${TITLE}\\.([\\s\\S]*)$`);
const ANSWERED = new RegExp(`^(.+?) answered your question ${TITLE}:([\\s\\S]*)$`);

const say = (key: string, params?: Record<string, string>) => t(`assistantReports.${key}`, params);

function sentence(text: string): string | null {
  for (const [re, key, names] of COMPILED) {
    const m = re.exec(text);
    if (!m) continue;
    const params: Record<string, string> = {};
    names.forEach((name, i) => {
      const value = m[i + 1] ?? "";
      // The sentence around a reason has its own full stop; a cause ends the text.
      if (name === "cause") params.reason = backendLine(value);
      else params[name] = name === "reason" ? backendLine(value).replace(/\.$/, "") : value;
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
  const finished = FINISHED.exec(body);
  const m = finished ?? ANSWERED.exec(body);
  if (m) return say(finished ? "finished" : "answered", { company: m[1] ?? "", title: m[2] ?? "" }) + headings(m[3] ?? "");
  // delegate.rs with_reason: a second line when a model chose the company.
  const at = kind === "confirmation" ? body.lastIndexOf("\nWhy there: ") : -1;
  const said = sentence(at < 0 ? body : body.slice(0, at));
  if (said === null) return body;
  return at < 0 ? said : `${said}\n${say("why", { reason: body.slice(at + "\nWhy there: ".length) })}`;
}

/** state.rs: the short line under a piece of work. "in progress" and the like repeat the status mark. */
const DETAILS: readonly [RegExp, string, ("name" | "count")?][] = [
  [/^(.+) is on it, /, "working", "name"],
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
export function assistantReason(detail: string): string | null {
  return /^(?:waiting|blocked|failed|planning failed): ([\s\S]+)$/.exec(detail)?.[1] ?? null;
}

/** The short line in one piece, in the chosen language. */
export function assistantDetail(detail: string): string {
  const reason = assistantReason(detail);
  if (reason !== null) return backendLine(reason);
  if (Object.hasOwn(STATES, detail)) return t(`assistant.state.${STATES[detail]}`);
  for (const [re, key, param] of DETAILS) {
    const m = re.exec(detail);
    if (m) return say(key, param ? { [param]: m[1] ?? "" } : undefined);
  }
  return backendLine(detail);
}
