import type { QueryClient } from "@tanstack/react-query";
import { extensionsApi, type ExtensionGrant } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { GRANTS_KEY } from "@/lib/grants";

/**
 * Giving or taking one app or skill. `named`: what the screen said comes into effect with it. Whatever the
 * answer, the lists are loaded again: the backend also refuses because they have changed.
 */
export function grantSwitch(client: QueryClient, companyId: string, employeeId: string | null, named: string[] | undefined) {
  return {
    mutationFn: ({ g, on }: { g: ExtensionGrant; on: boolean }) => extensionsApi.setGrant(companyId, employeeId, g.tool, on, named),
    onSettled: () => Promise.all([queryKeys.extensions, queryKeys.org, GRANTS_KEY].map((queryKey) => client.invalidateQueries({ queryKey }))),
  };
}
