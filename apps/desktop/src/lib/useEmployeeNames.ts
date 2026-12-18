import { useMemo } from "react";
import { useOrgView } from "./queries";

/** Employee id -> name for one company (retired included, so old records still read). */
export function useEmployeeNames(companyId: string): (id: string | null | undefined) => string | null {
  const org = useOrgView(companyId, true);
  const names = useMemo(() => new Map((org.data?.employees ?? []).map((r) => [r.employee.id, r.employee.name])), [org.data]);
  return (id) => (id ? (names.get(id) ?? null) : null);
}
