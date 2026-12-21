import { toAppError } from "@/lib/api";
import { AGENT_APPS, extensionsApi } from "@/lib/api-extensions";
import { t } from "@/lib/i18n";

/**
 * Lets one employee work through the agent apps on this PC. The company comes first: the app refuses
 * a person what their company does not allow. When the second step fails, a company rule added for it
 * is taken back, and the error says so when that fails too.
 */
export async function allowAgentApps(companyId: string, employeeId: string): Promise<void> {
  // Asked now, not read from the screen: a rule that was there before must stay.
  const there = (await extensionsApi.grants(companyId, null)).some((g) => g.tool === AGENT_APPS && g.company_allows);
  if (!there) await extensionsApi.setGrant(companyId, null, AGENT_APPS, true);
  try {
    await extensionsApi.setGrant(companyId, employeeId, AGENT_APPS, true);
  } catch (e) {
    if (there) throw e;
    try {
      await extensionsApi.setGrant(companyId, null, AGENT_APPS, false);
    } catch (undo) {
      throw new Error(`${toAppError(e).message} ${t("externalAgents.companyStays", { reason: toAppError(undo).message })}`);
    }
    throw e;
  }
}
