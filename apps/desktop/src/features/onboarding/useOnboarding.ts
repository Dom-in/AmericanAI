/** The getting-started guide's progress, read from live backend data. */
import { useMemo } from "react";
import { onboardingProgress, type OnboardingProgress } from "@/lib/onboarding";
import { useAccounts, useAgentRuns, useCompanies, useModels, useTasks } from "@/lib/queries";

const ALL_TASKS = {} as const;

export interface OnboardingState {
  /** `null` until every source has loaded once: no step is guessed. */
  progress: OnboardingProgress | null;
  error: Error | null;
  retry: () => void;
}

export function useOnboarding(): OnboardingState {
  const accounts = useAccounts();
  const models = useModels();
  const companies = useCompanies();
  const tasks = useTasks(ALL_TASKS);
  const runs = useAgentRuns(null);

  const progress = useMemo(() => {
    if (!accounts.data || !models.data || !companies.data || !tasks.data || !runs.data) return null;
    return onboardingProgress({ accounts: accounts.data, models: models.data, companies: companies.data, tasks: tasks.data, runs: runs.data });
  }, [accounts.data, models.data, companies.data, tasks.data, runs.data]);

  const error = accounts.error ?? models.error ?? companies.error ?? tasks.error ?? runs.error ?? null;
  const retry = () => {
    for (const q of [accounts, models, companies, tasks, runs]) if (q.error) void q.refetch();
  };
  return { progress, error, retry };
}
