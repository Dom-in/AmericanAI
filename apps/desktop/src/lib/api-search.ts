/**
 * Global search (aai-app: search.rs). Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type ConversationId, type EmployeeId, type IsoDateTime, type ProjectId, type TaskId } from "./api";

export const SEARCH_KINDS = ["company", "employee", "task", "project", "conversation", "message"] as const;
export type SearchKind = (typeof SEARCH_KINDS)[number];

export type SearchTarget =
  | { screen: "company"; id: CompanyId }
  | { screen: "employee"; id: EmployeeId }
  | { screen: "task"; id: TaskId }
  | { screen: "project"; id: ProjectId }
  | { screen: "conversation"; id: ConversationId }
  | { screen: "departments"; company_id: CompanyId }
  /** A channel or the announcements, on the Communication page. */
  | { screen: "channel"; id: string }
  | { screen: "none" };

export interface SearchHit {
  kind: SearchKind;
  title: string;
  detail: string | null;
  company_id: CompanyId | null;
  company_name: string | null;
  at: IsoDateTime | null;
  target: SearchTarget;
}

export interface GlobalSearchQuery {
  text: string;
  company?: CompanyId | null;
  limit_per_kind?: number | null;
}

export interface GlobalSearchResults {
  text: string;
  hits: SearchHit[];
  truncated: SearchKind[];
}

export const searchApi = {
  search: (query: GlobalSearchQuery) => call<GlobalSearchResults>("global_search", { query }),
};
