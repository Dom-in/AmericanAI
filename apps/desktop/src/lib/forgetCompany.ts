/**
 * After a company is deleted nothing may keep asking the backend about it:
 * every read of the company or one of its people would only come back
 * `not_found`. Its queries are cancelled and dropped from the cache, so no
 * invalidation (the delete itself, or the `company_deleted` event that
 * follows) reads them again.
 */
import type { Query, QueryClient } from "@tanstack/react-query";
import type { Company, OrgView } from "./api";
import { queryKeys } from "./events";

/** Parsed JSON text, or `undefined` when the text is not a JSON object or array. */
function parsed(text: string): unknown {
  if (!/^[[{]/.test(text)) return undefined;
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return undefined;
  }
}

/** The key names one of `ids`: as a whole part, or as a value inside one (filters are kept as JSON text). */
export function keyMentions(key: readonly unknown[], ids: ReadonlySet<string>): boolean {
  const seen = (part: unknown): boolean => {
    if (typeof part === "string") {
      if (ids.has(part)) return true;
      const inner = parsed(part);
      return inner !== undefined && seen(inner);
    }
    if (Array.isArray(part)) return part.some(seen);
    if (part !== null && typeof part === "object") return Object.values(part).some(seen);
    return false;
  };
  return key.some(seen);
}

/** The company's people as this window last read them, retired ones included. */
function cachedPeople(client: QueryClient, companyId: string): string[] {
  return client
    .getQueriesData<OrgView>({ queryKey: ["org", "view", companyId] })
    .flatMap(([, view]) => view?.employees.map((r) => r.employee.id) ?? []);
}

/**
 * Take the company off the list, then cancel and drop every query about it
 * or its people. Returns the ids that were forgotten.
 */
export function forgetCompanyQueries(client: QueryClient, companyId: string, employeeIds: readonly string[] = []): ReadonlySet<string> {
  const ids = new Set([companyId, ...employeeIds, ...cachedPeople(client, companyId)].filter((id) => id !== ""));
  // The list first, so no screen picks the deleted company while the rest is read again.
  client.setQueryData<Company[]>(queryKeys.companyList, (list) => list?.filter((c) => c.id !== companyId));
  const predicate = (q: Query) => keyMentions(q.queryKey, ids);
  void client.cancelQueries({ predicate });
  client.removeQueries({ predicate });
  return ids;
}

/** The deleted company's id from a `company_deleted` event (aai-app company_delete). */
export function deletedCompanyId(payload: unknown): string | null {
  const id = (payload as { company_id?: unknown } | null)?.company_id;
  return typeof id === "string" && id !== "" ? id : null;
}
