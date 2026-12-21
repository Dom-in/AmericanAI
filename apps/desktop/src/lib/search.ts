/** Global search in the command palette: where a result leads and how results become palette rows. */
import type { SearchHit, SearchKind, SearchTarget } from "./api-search";
import { tr } from "./i18n";
import { PROJECT_STATUS } from "./projects";
import { TASK_STATUS } from "./work";

export const SEARCH_SECTION: Record<SearchKind, string> = {
  company: "Companies",
  employee: "Employees",
  task: "Tasks",
  project: "Projects",
  conversation: "Conversations",
  message: "Messages",
};
for (const k of Object.keys(SEARCH_SECTION) as SearchKind[]) {
  const english = SEARCH_SECTION[k];
  Object.defineProperty(SEARCH_SECTION, k, { enumerable: true, configurable: true, get: () => tr(`records.search.section.${k}`, english) });
}

/** The route a result opens, or null when no screen shows it. */
export function searchHref(target: SearchTarget): string | null {
  switch (target.screen) {
    case "company":
      return "/companies";
    case "employee":
      return `/employees/${target.id}`;
    case "task":
      return `/tasks/${target.id}`;
    case "project":
      return `/projects/${target.id}`;
    case "conversation":
      return `/workspace/${target.id}`;
    case "departments":
      return "/departments";
    case "channel":
      return `/communication/${target.id}`;
    case "none":
      return null;
  }
}

/** The company a result should make current before opening (company-scoped screens show the current company). */
export function searchCompany(hit: Pick<SearchHit, "company_id" | "target">): string | null {
  if (hit.target.screen === "departments") return hit.target.company_id;
  if (hit.target.screen === "company") return hit.target.id;
  return hit.company_id;
}

/** aai-app search.rs starts a task's or project's detail with its status in English ("in progress, Ada"). */
function detailText(hit: { kind?: SearchKind; detail: string | null }): string | null {
  if (!hit.detail || (hit.kind !== "task" && hit.kind !== "project")) return hit.detail;
  const [, status = "", rest = ""] = /^([a-z ]+)(.*)$/s.exec(hit.detail) ?? [];
  const id = status.replaceAll(" ", "_");
  const label = hit.kind === "task" ? TASK_STATUS[id as keyof typeof TASK_STATUS]?.label : PROJECT_STATUS[id as keyof typeof PROJECT_STATUS]?.label;
  return label ? label + rest : hit.detail;
}

/** The secondary text of a result row: its detail and, across companies, which company. */
export function searchHint(hit: Pick<SearchHit, "detail" | "company_name"> & { kind?: SearchKind }, showCompany: boolean): string | undefined {
  const parts = [detailText(hit), showCompany ? hit.company_name : null].filter((p): p is string => !!p);
  return parts.length > 0 ? parts.join(" · ") : undefined;
}

/** Debounce delay before a typed query is sent. */
export const SEARCH_DELAY_MS = 150;
/** Shortest query that is searched. */
export const SEARCH_MIN_CHARS = 2;

export function searchable(text: string): boolean {
  return text.trim().length >= SEARCH_MIN_CHARS;
}
