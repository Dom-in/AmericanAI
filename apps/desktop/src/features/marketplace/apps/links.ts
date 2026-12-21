/**
 * What other Marketplace tabs (Skills) may use to point at an app: whether
 * it is connected and where its card lives. Example: a skill that needs
 * GitHub shows "needs the GitHub app" linking to `appCardLink("github")`.
 */
import { useQuery } from "@tanstack/react-query";
import { APPS_QUERY_KEY, appsApi, type AppsOverview } from "@/lib/api-apps";
import { marketplacePath } from "../registry";

export { APPS_QUERY_KEY };

export const useApps = () => useQuery({ queryKey: APPS_QUERY_KEY, queryFn: appsApi.list });

/** The app's page in the Marketplace. */
export function appCardLink(appId: string): string {
  return marketplacePath("apps", appId);
}

/** Whether an app is connected: its account (GitHub), or its server, which still exists. From an overview already loaded. */
export function isAppConnectedIn(overview: AppsOverview | undefined, appId: string): boolean | undefined {
  if (!overview) return undefined;
  const card = overview.apps.find((c) => c.app.id === appId);
  return !!card && (card.signed_in || !!card.connection?.server_present);
}

/** Whether an app is connected, asking the backend. */
export async function isAppConnected(appId: string): Promise<boolean> {
  return isAppConnectedIn(await appsApi.list(), appId) ?? false;
}

/**
 * For lists: a check to call per app id while rendering. Until the apps have
 * loaded (or if loading failed) every app counts as not connected, so a skill
 * shows what it needs, which is true either way.
 */
export function useAppConnected(): (appId: string) => boolean {
  const overview = useApps().data;
  return (appId) => isAppConnectedIn(overview, appId) ?? false;
}

/** The same as a hook: `undefined` while loading. */
export function useIsAppConnected(appId: string): boolean | undefined {
  return isAppConnectedIn(useApps().data, appId);
}
