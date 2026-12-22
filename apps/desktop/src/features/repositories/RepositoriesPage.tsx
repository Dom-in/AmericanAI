/** The Repositories route: the screen over the real Tauri commands (lib/api-repositories.ts). */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { useNavigate } from "react-router";
import { Button } from "@/components/ui";
import { GitHubDialog } from "@/features/github-account/GitHubDialog";
import { GuideLink } from "@/features/pull-request-guide/GuideLink";
import { gitAccountsKey, githubApi } from "@/lib/api-github-account";
import { repositoriesApi } from "@/lib/api-repositories";
import { queryKeys } from "@/lib/events";
import { toast } from "@/lib/toast";
import { useT } from "@/lib/i18n";
import { RepositoriesScreen } from "./RepositoriesScreen";
import type { RepositoriesApi } from "./types";

export function RepositoriesPage() {
  const navigate = useNavigate();
  const t = useT();
  const accounts = useQuery({ queryKey: gitAccountsKey, queryFn: githubApi.accounts });
  const client = useQueryClient();
  // The first repository puts this page in the navigation.
  const api = useMemo<RepositoriesApi>(
    () => ({
      ...repositoriesApi,
      connectRepository: async (input) => {
        const repo = await repositoriesApi.connectRepository(input);
        void client.invalidateQueries({ queryKey: queryKeys.repositories });
        return repo;
      },
      forgetRepository: async (id) => {
        const done = await repositoriesApi.forgetRepository(id);
        void client.invalidateQueries({ queryKey: queryKeys.repositories });
        return done;
      },
    }),
    [client],
  );
  // The GitHub dialog lives here, not in the button: the button goes away once an account exists.
  const [adding, setAdding] = useState<{ then: () => void } | null>(null);
  return (
    <>
      <RepositoriesScreen
        api={api}
        // The prerequisite prompt (AppShell) offers installs for missing tools on its own.
        onInstallPrereq={(prereq) => toast("info", t("repositories.page.installHint", { name: prereq.name }))}
        onOpenTask={(taskId) => void navigate(`/tasks/${taskId}`)}
        needsAccount={accounts.data !== undefined && !accounts.data.some((a) => a.enabled && a.has_token)}
        addAccount={(then) => (
          <Button variant="primary" onClick={() => setAdding({ then })}>
            {t("githubAccount.connect")}
          </Button>
        )}
        reachable={githubApi.repositories}
        guide={<GuideLink intro={t("prGuide.offer")} />}
      />
      {adding && (
        <GitHubDialog
          onClose={(connected) => {
            setAdding(null);
            if (connected) adding.then();
          }}
        />
      )}
    </>
  );
}
