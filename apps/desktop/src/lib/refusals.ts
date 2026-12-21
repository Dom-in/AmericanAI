/**
 * What the owner can do about a refusal, by the backend's stable code (aai-core refusal.rs).
 *
 * The words are `refusals.<code>.why` and `.do`; here every code gets the one button beside them.
 * A button only opens the normal place where the owner decides: it never gives a permission,
 * spends money or ends a stop by itself. Texts and steps are tested against refusal-codes.json,
 * so a new code cannot ship without both.
 */
import { AppError } from "./api";
import { setCurrentCompanyId } from "./company";
import { scrub, type ErrorParams } from "./i18n/errors";

/** Ids of what the refusal is about: `task`, `employee`, `company`. Never shown. */
export type About = Readonly<Record<string, string>>;

/** aai-core `Refusal` as the `task_hold` command returns it. */
export interface BackendRefusal {
  code: string;
  message: string;
  facts: ErrorParams;
  about: Record<string, string>;
}

const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
const id = (about: About, what: string): string | null => {
  const v = about[what];
  return v && UUID.test(v) ? v : null;
};
const one = (list: string, about: About, what: string, spot = "") => {
  const v = id(about, what);
  return v ? `${list}/${v}${spot}` : list;
};

/** Every place a button can lead to; the label is `refusals.go.<name>`. */
export const PLACES = {
  teamMap: () => "/employees?view=map",
  pause: () => "/companies#pauses",
  employee: (a) => one("/employees", a, "employee"),
  atOnce: (a) => one("/employees", a, "employee", "#wake-rules"),
  people: () => "/employees",
  hire: () => "/employees?hire=1",
  tasks: () => "/tasks",
  task: (a) => one("/tasks", a, "task"),
  otherTask: (a) => one("/tasks", a, "task"),
  companyLimits: () => "/companies?edit=limits",
  reviews: () => "/reviews",
  results: () => "/results",
  connectAi: () => "/connections",
  aiAccounts: () => "/connections",
  models: () => "/models",
  budgets: () => "/budgets",
  decide: () => "/reviews",
  answer: () => "/questions",
  passphrase: () => "/settings?tab=safety",
} satisfies Record<string, (about: About) => string>;
export type PlaceName = keyof typeof PLACES;

export interface Step {
  /** i18n key of the button. */
  label: string;
  /** Where it leads; null opens the question whether to release the emergency stop. */
  to: string | null;
}

export const placeStep = (name: PlaceName, about: About = {}): Step => ({ label: `refusals.go.${name}`, to: (PLACES[name] as (a: About) => string)(about) });
export const RELEASE_STOP: Step = { label: "app.releaseStop", to: null };

const taskPart = (spot: string) => (a: About): Step => ({ ...placeStep("task", a), to: one("/tasks", a, "task", spot) });
const go = (name: PlaceName) => (a: About) => placeStep(name, a);

/** One step per code of refusal-codes.json. */
export const STEPS = {
  emergency_stop: () => RELEASE_STOP,
  company_stopped: go("teamMap"),
  company_paused: go("pause"),
  department_paused: go("pause"),
  employee_paused: go("employee"),
  task_closed: go("tasks"),
  task_unassigned: go("task"),
  task_waits: taskPart("#task-parts"),
  task_unproven: taskPart("#task-conditions"),
  subtasks_open: go("task"),
  pull_request_open: taskPart("#task-pull-request"),
  employee_busy: go("otherTask"),
  employee_full: go("atOnce"),
  company_full: go("companyLimits"),
  review_queue_full: go("reviews"),
  task_overlaps: go("otherTask"),
  result_on_hold: go("results"),
  result_needs_model: go("employee"),
  no_boss: go("hire"),
  no_ai: go("connectAi"),
  ai_unavailable: go("aiAccounts"),
  ai_not_allowed: go("models"),
  ai_key_refused: go("aiAccounts"),
  ai_limit: go("aiAccounts"),
  spending_limit: go("budgets"),
  approval_waits: go("decide"),
  question_waits: go("answer"),
  headcount_limit: go("companyLimits"),
  employee_left: go("people"),
} satisfies Record<string, (about: About) => Step>;
export type RefusalCode = keyof typeof STEPS;

export const isRefusalCode = (code: string): code is RefusalCode => Object.hasOwn(STEPS, code);

/** Errors that had a code before refusals did, and the place that puts them right. */
const OTHER_CODES: Readonly<Record<string, PlaceName>> = {
  "gateway.auth": "aiAccounts",
  "gateway.missing_credential": "aiAccounts",
  "gateway.quota_exhausted": "aiAccounts",
  "gateway.no_route": "aiAccounts",
  "session.no_passphrase": "passphrase",
  "session.no_passphrase_user": "passphrase",
};

export interface Refused {
  code: RefusalCode;
  params: ErrorParams;
  about: About;
  /** English, for "Details": without secrets and paths. */
  detail: string;
}

/** The refusal in anything a command rejected with; null when it is another kind of error. */
export function refusedBy(error: unknown): Refused | null {
  if (!(error instanceof AppError) || !error.key?.startsWith("refusal.")) return null;
  const code = error.key.slice("refusal.".length);
  return isRefusalCode(code) ? { code, params: error.params, about: error.about, detail: scrub(error.message) } : null;
}

export const fromBackend = (r: BackendRefusal): AppError => new AppError({ code: "conflict", message: r.message, provider_kind: null, retry_after_secs: null, key: `refusal.${r.code}`, params: r.facts, about: r.about });

/** The button that belongs beside an error, or null when there is no one place that helps. */
export function stepFor(error: unknown): { step: Step; about: About } | null {
  const refused = refusedBy(error);
  if (refused) return { step: STEPS[refused.code](refused.about), about: refused.about };
  if (!(error instanceof AppError)) return null;
  const code = error.key ?? (error.providerKind ? `gateway.${error.providerKind}` : null);
  const place = code ? OTHER_CODES[code] : undefined;
  return place ? { step: placeStep(place), about: {} } : null;
}

/** The page shows the company the refusal is about, not the one last looked at. */
export function showCompanyOf(about: About): void {
  const company = id(about, "company");
  if (company) setCurrentCompanyId(company);
}

// ---- the question whether to release the emergency stop ------------------------------------------

const RELEASE = "aai:ask-release-stop";

/** Opens the app's own question; nothing is released until the owner confirms it there. */
export const askReleaseStop = () => window.dispatchEvent(new Event(RELEASE));

export function onAskReleaseStop(open: () => void): () => void {
  window.addEventListener(RELEASE, open);
  return () => window.removeEventListener(RELEASE, open);
}
