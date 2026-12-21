/** What the delete dialog says and what the window forgets afterwards. */
import type { QueryClient } from "@tanstack/react-query";
import type { Company } from "@/lib/api";
import type { CompanyContents } from "@/lib/api-company-delete";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { closedGroups, drafts, openTabs } from "../chat/stored";
import { markFirstRunDone } from "../first-run/gate";

/** What goes, in words, without the kinds there are none of. */
export function contentLines(c: CompanyContents): string[] {
  const line = (count: number, key: string) => (count > 0 ? [t(key, { count })] : []);
  return [
    ...line(c.employees, "org.nEmployees"),
    ...(c.tasks > 0 ? [`${t("companyDelete.nTasks", { count: c.tasks })}${c.open_tasks > 0 ? ` (${t("companyDelete.nOpen", { count: c.open_tasks })})` : ""}`] : []),
    ...line(c.chats, "companyDelete.nChats"),
    ...line(c.automations, "companyDelete.nAutomations"),
    ...line(c.knowledge, "companyDelete.nKnowledge"),
    ...line(c.documents, "companyDelete.nDocuments"),
    ...line(c.analysis_copies, "companyDelete.nAnalysisCopies"),
    ...line(c.projects, "companyDelete.nProjects"),
    ...line(c.goals, "companyDelete.nGoals"),
    ...line(c.waiting, "companyDelete.nWaiting"),
  ];
}

/** The backend trims both sides too. */
export function nameMatches(typed: string, name: string): boolean {
  return typed.trim() !== "" && typed.trim() === name.trim();
}

/** Leave nothing in this window that points at the company or its people. */
export function forgetCompany(client: QueryClient, companyId: string, employeeIds: readonly string[]): void {
  const gone = new Set(employeeIds);
  openTabs.set((tabs) => tabs.filter((id) => !gone.has(id)));
  drafts.set((all) => Object.fromEntries(Object.entries(all).filter(([id]) => !gone.has(id))));
  closedGroups.set((keys) => keys.filter((k) => !k.includes(companyId)));
  // Whoever deletes the last company has used the app: the first-launch setup is not shown again.
  markFirstRunDone();
  // The list first, so no screen asks for the deleted company while the rest is read again.
  client.setQueryData<Company[]>(queryKeys.companyList, (list) => list?.filter((c) => c.id !== companyId));
  void client.invalidateQueries();
}
