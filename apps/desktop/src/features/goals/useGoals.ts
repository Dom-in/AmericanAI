import { useQuery } from "@tanstack/react-query";
import { goalsApi } from "@/lib/api-goals";
import { queryKeys } from "@/lib/events";

/** A company's goals with everything linked to them: one query, shared by the panel and every card. */
export const useCompanyGoals = (companyId: string) => useQuery({ queryKey: queryKeys.companyGoals(companyId), queryFn: () => goalsApi.list(companyId) });
