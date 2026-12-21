/**
 * `ChatGptPlanNote` for an employee: under the message box of their chat and
 * on their page. Shows nothing unless their AI is the ChatGPT account in use,
 * or an agent app on the owner's own account and plan. Either way it says
 * that whoever gives them work uses that plan.
 */
import { useQuery } from "@tanstack/react-query";
import { hasBackend, type EmployeeProfileView } from "@/lib/api";
import { extAgentsApi } from "@/lib/api-ext-agents";
import { fallbackChainApi } from "@/lib/api-staffing";
import { queryKeys } from "@/lib/events";
import { useLocale } from "@/lib/i18n";
import { ownersAppText } from "@/features/external-agents/logic";
import { ChatGptPlanNote } from "./ChatGptPlanNote";
import { planAccountOf } from "./planAccount";

export function EmployeePlanNote({ employeeId, name, profile }: { employeeId: string; name: string; profile: Pick<EmployeeProfileView, "current_run" | "recent_runs"> | undefined }) {
  useLocale();
  // The same entry as the chat's "first model".
  const chain = useQuery({ queryKey: [...queryKeys.staffing, "chain", employeeId], queryFn: () => fallbackChainApi.getChain(employeeId), enabled: hasBackend() });
  const staffedOn = useQuery({ queryKey: [...queryKeys.extAgents, "staffing", employeeId], queryFn: () => extAgentsApi.staffing(employeeId), enabled: hasBackend() });
  const agents = useQuery({ queryKey: queryKeys.extAgents, queryFn: extAgentsApi.list, enabled: hasBackend() && Boolean(staffedOn.data) });
  const app = ownersAppText(agents.data, staffedOn.data, name);
  if (app) return <p className="chatgpt-plan-note">{app}</p>;
  return <ChatGptPlanNote accountId={planAccountOf(chain.data?.chain ?? null, profile)} shared />;
}
