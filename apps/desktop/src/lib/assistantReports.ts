/**
 * What the main assistant says by itself: the fixed English sentences of crates/aai-assistant
 * (service/delegate.rs when it sent something, follow.rs when it reports back), in the chosen
 * language. Titles, names and what an employee wrote stay as they are. Text that is not one of
 * these sentences is shown as it came.
 */
import type { AssistantMessage } from "./api-assistant";
import { backendLine } from "./backendText";
import { t } from "./i18n";

const TITLE = "\u201c([\\s\\S]+?)\u201d";
type Rule = [pattern: string, key: string, params: readonly ("company" | "title" | "reason" | "count" | "name" | "role")[]];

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
      // The sentence around the reason has its own full stop.
      params[name] = name === "reason" ? backendLine(value).replace(/\.$/, "") : value;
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
