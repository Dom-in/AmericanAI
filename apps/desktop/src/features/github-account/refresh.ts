/** After a GitHub account was connected, changed or disconnected: everything that shows it. */
import type { QueryClient } from "@tanstack/react-query";
import { gitAccountsKey } from "@/lib/api-github-account";
import { queryKeys } from "@/lib/events";

export function refreshGithub(client: QueryClient): void {
  // The Apps and "updates in Discord" lists are under `extensions`; automations say when their repository is gone.
  for (const queryKey of [gitAccountsKey, queryKeys.extensions, queryKeys.repositories, queryKeys.automations]) void client.invalidateQueries({ queryKey });
}
