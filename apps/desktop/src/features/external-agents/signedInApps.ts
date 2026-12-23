/**
 * The agent apps the owner signed in to (Claude Code and others). Employees
 * work and answer through them without any AI account, so "nothing is
 * connected" is true only when there is neither an account nor one of these.
 */
import { useQuery } from "@tanstack/react-query";
import { hasBackend } from "@/lib/api";
import { extAgentsApi, type ExtAgentView } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";
import { appName } from "./logic";

export type SignedInAppFacts = Pick<ExtAgentView, "saved" | "enabled" | "connection"> & { spec: { display_name: string }; preset?: string | null };

/** Names of the apps an employee can work through right now. */
export function signedInApps(agents: readonly SignedInAppFacts[]): string[] {
  return agents.filter((a) => a.saved && a.enabled && (a.connection.state === "signed_in" || a.connection.state === "key_set")).map((a) => appName(a.spec.display_name, a.preset));
}

/**
 * Asked only when `wanted` (no AI account is there to answer the question):
 * the list looks at each app on this PC. `undefined` until known; an app list
 * that cannot be read counts as none.
 */
export function useSignedInApps(wanted: boolean): string[] | undefined {
  const agents = useQuery({ queryKey: queryKeys.extAgents, queryFn: extAgentsApi.list, enabled: wanted && hasBackend() });
  if (!wanted || agents.isError) return [];
  return agents.data && signedInApps(agents.data);
}
