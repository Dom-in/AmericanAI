/**
 * What the person has, so that areas which need it are listed. Most people never connect code: the
 * Repositories page is listed once a git account or a repository exists.
 */
import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { gitAccountsKey, githubApi } from "@/lib/api-github-account";
import { repositoriesApi } from "@/lib/api-repositories";
import { queryKeys } from "@/lib/events";
import type { NavNeed, NavNeeds } from "./nav";

/** Under `repositories`, so connecting or disconnecting refreshes it. */
export const HAS_REPOSITORY_KEY = [...queryKeys.repositories, "any"] as const;

/** One question to the backend: the list, or that it could not be read. */
export interface Asked {
  data: readonly unknown[] | undefined;
  isError: boolean;
}

/**
 * Whether anything about code is worth listing. A question that failed counts as yes: a page
 * somebody uses must not disappear because of an error.
 */
export function usesCode(accounts: Asked, repositories: Asked): boolean {
  return [accounts, repositories].some((q) => (q.data ? q.data.length > 0 : q.isError));
}

/** Whether a git account (GitHub or another service) or a repository is there. */
export function useUsesCode(): boolean {
  const accounts = useQuery({ queryKey: gitAccountsKey, queryFn: githubApi.accounts });
  const repositories = useQuery({ queryKey: HAS_REPOSITORY_KEY, queryFn: repositoriesApi.listRepositories });
  return usesCode(accounts, repositories);
}

export function useNavNeeds(): NavNeeds {
  const code = useUsesCode();
  return useMemo(() => new Set<NavNeed>(code ? ["code"] : []), [code]);
}
