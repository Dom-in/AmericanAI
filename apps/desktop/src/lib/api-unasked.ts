/**
 * What each employee may do without asking (aai-app unasked; src-tauri commands/unasked.rs).
 * The answers come from the gatekeeper that decides the real calls. Same mirroring rules as `api.ts`.
 */
import { call, type ApprovalPolicy, type CompanyId, type EmployeeId } from "./api";
import { type SavedFile, utcOffsetMinutes } from "./api-save-as";

export const ANSWERS = ["alone", "asks", "never", "depends"] as const;
export type Answer = (typeof ANSWERS)[number];
export const REASONS = ["routine", "policy", "own_rule", "repository_choice", "destructive", "every_time", "tool", "other", "not_given", "company_off", "nobody", "no_abilities", "blocked", "mixed", "call_details"] as const;
export type Reason = (typeof REASONS)[number];
export const GROUPS = ["files_read", "files_change", "programs", "internet", "messages", "git", "apps", "own_work", "other"] as const;
export type RuleGroup = (typeof GROUPS)[number];
export type Ability = "read_files" | "inspect_programs" | "change_files" | "run_commands" | "build_and_test" | "use_internet" | "send_messages" | "use_git" | "suggest_tasks";

export interface LineAnswer {
  /** Text key (`unasked.line.*`), or "tool" for a tool without a text of its own. */
  key: string;
  tool_name: string | null;
  app: string | null;
  answer: Answer;
  reason: Reason;
}
export interface AbilityState {
  ability: Ability;
  on: boolean;
  company_allows: boolean;
}
export interface GroupAnswer {
  group: RuleGroup;
  answer: Answer;
  lines: LineAnswer[];
  abilities: AbilityState[];
}
export interface Held {
  tool: string;
  /** The name of the app or skill; the tool itself for an own one. */
  label: string;
}
export interface UnaskedView {
  employee: EmployeeId;
  name: string;
  company: CompanyId;
  standing: "employed" | "suspended" | "left";
  /** When this employee asks: the stricter of the company's setting and their own rule. */
  policy: ApprovalPolicy;
  company_policy: ApprovalPolicy;
  /** Everything is stopped; the answers count once the stop is released. */
  stopped: boolean;
  /** An outside program does this employee's work and does not ask the gatekeeper. */
  outside_agent: { id: string; name: string } | null;
  plan_first: { mode: "always" } | { mode: "large"; min_effort: number | null } | null;
  /** False while they hold nothing: their work then needs no AI that can use tools. */
  uses_tools: boolean;
  /** Held, but without effect until they are given something. */
  without_effect: Held[];
  /** The AI they ask first, if it is connected, and whether it can use tools. */
  first_ai: { name: string; tools: "yes" | "no" | "unknown" } | null;
  groups: GroupAnswer[];
  /** Opens and searches ordinary files alone also in work an automation started; nearly everything else is refused there. */
  reads_in_automations: boolean;
  for_everyone: LineAnswer[];
}

export const unaskedApi = {
  view: (employeeId: EmployeeId) => call<UnaskedView>("unasked_view", { employeeId }),
  /** Taking back reaches work under way; giving counts from the next piece of work. */
  /** `named`: the tools the screen said come into effect with it; the backend refuses if one is missing. */
  set: (employeeId: EmployeeId, ability: Ability, on: boolean, named: string[]) => call<null>("unasked_set", { employeeId, ability, on, named }),
  /** The backend writes the file and opens the save dialog itself. `null`: cancelled. */
  save: (companyId: CompanyId, texts: Record<string, string>) => call<SavedFile | null>("unasked_save", { companyId, texts, offsetMinutes: utcOffsetMinutes() }),
};
