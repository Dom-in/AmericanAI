/**
 * `ChatGptPlanNote` for an employee: under the message box of their chat and
 * on their page. Shows nothing unless their AI is the ChatGPT account in use.
 */
import { useQuery } from "@tanstack/react-query";
import { hasBackend, type EmployeeProfileView } from "@/lib/api";
import { fallbackChainApi } from "@/lib/api-staffing";
import { queryKeys } from "@/lib/events";
import { ChatGptPlanNote } from "./ChatGptPlanNote";
import { planAccountOf } from "./planAccount";

export function EmployeePlanNote({ employeeId, profile }: { employeeId: string; profile: Pick<EmployeeProfileView, "current_run" | "recent_runs"> | undefined }) {
  // The same entry as the chat's "first model".
  const chain = useQuery({ queryKey: [...queryKeys.staffing, "chain", employeeId], queryFn: () => fallbackChainApi.getChain(employeeId), enabled: hasBackend() });
  return <ChatGptPlanNote accountId={planAccountOf(chain.data?.chain ?? null, profile)} />;
}
