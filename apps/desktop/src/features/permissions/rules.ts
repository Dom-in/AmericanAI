/** Presentation of what an employee may do without asking. No JSX; unit tested in `rules.test.ts`. */
import type { ApprovalPolicy } from "@/lib/api";
import { ANSWERS, GROUPS, REASONS, type Answer, type LineAnswer } from "@/lib/api-unasked";
import { t, tr } from "@/lib/i18n";
import type { WorkTone as Tone } from "@/lib/work";

export const ANSWER_TONE: Record<Answer, Tone> = { alone: "ok", asks: "warn", never: "neutral", depends: "accent" };

/** Every line with a text of its own (aai-app unasked/lines.rs; a test compares both lists). */
export const LINE_KEYS = [
  "read_files", "code_index", "inspect_programs", "secret_files", "outside_folder", "write_files", "delete_file", "delete_folder",
  "harmless_command", "look_at_pc", "project_program", "wiping_command", "format_code", "build_test", "install_programs",
  "web_search", "web_read", "web_download", "home_network",
  "message_colleague", "report_problem", "message_owner", "message_everyone", "read_messages", "ask_owner",
  "git_look", "git_commit", "git_push", "git_pull_request",
  "own_task", "hand_in_result", "hand_in_plan", "suggest_task", "hire_options", "hire_models", "own_notes", "company_notes", "research_notes",
] as const;

/** What a line is about, in words. A tool without a text shows its own name, after its app's. */
export function lineText(l: LineAnswer): string {
  if (l.tool_name) return l.app ? `${l.app}: ${l.tool_name}` : l.tool_name;
  return tr(`unasked.line.${l.key}`, l.key);
}

/** The lines by answer, in the order a person reads them: alone, asks, never, depends. */
export function byAnswer(lines: readonly LineAnswer[]): { answer: Answer; lines: LineAnswer[] }[] {
  return ANSWERS.map((answer) => ({ answer, lines: lines.filter((l) => l.answer === answer) })).filter((p) => p.lines.length > 0);
}

/** The approval settings, strictest first. */
export const POLICIES: readonly ApprovalPolicy[] = ["always_ask", "ask_for_high_risk", "allow_within_limits"];

/** The rules one employee can have beside "as the company": the stricter ones, and the one they have now. */
export function ruleChoices(company: ApprovalPolicy, own: ApprovalPolicy | null): ApprovalPolicy[] {
  return POLICIES.filter((p) => p === own || POLICIES.indexOf(p) < POLICIES.indexOf(company));
}

/** The words of the saved file (`ExportTexts`), in the app's language. */
export function exportTexts(): Record<string, string> {
  const texts: Record<string, string> = {
    title: t("unasked.fileTitle"),
    saved: t("saveAs.file.saved"),
    about: t("unasked.fileAbout"),
    outside_agent: t("unasked.outsideFile"),
    plan_first: t("unasked.planFirst"),
    money_title: t("unasked.group.money"),
    money: t("unasked.moneyBody"),
    allowed: t("unasked.fileAllowed"),
    allowed_none: t("unasked.fileAllowedNone"),
    until: t("unasked.fileUntil"),
    until_run_ends: t("unasked.fileUntilRunEnds"),
    for_everyone: t("unasked.forEveryone"),
  };
  const add = (prefix: string, names: readonly string[], from = `unasked.${prefix}`) => {
    for (const name of names) texts[`${prefix}.${name}`] = t(`${from}.${name}`);
  };
  add("answer", ANSWERS);
  add("group", GROUPS);
  add("reason", REASONS);
  add("line", LINE_KEYS);
  add("standing", ["suspended", "left"]);
  add("policy", POLICIES, "companies.policy");
  return texts;
}
