/** The Repositories route: the screen over the real Tauri commands (lib/api-repositories.ts). */
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useNavigate } from "react-router";
import { Button } from "@/components/ui";
import { GitHubDialog } from "@/features/github-account/GitHubDialog";
import { gitAccountsKey, githubApi } from "@/lib/api-github-account";
import { repositoriesApi } from "@/lib/api-repositories";
import { toast } from "@/lib/toast";
import { useT } from "@/lib/i18n";
import { RepositoriesScreen } from "./RepositoriesScreen";

const reachable = async (accountId: string) => (await githubApi.access(accountId)).repositories.map((r) => r.full_name);

export function RepositoriesPage() {
  const navigate = useNavigate();
  const t = useT();
  const accounts = useQuery({ queryKey: gitAccountsKey, queryFn: githubApi.accounts });
  // The GitHub dialog lives here, not in the button: the button goes away once an account exists.
  const [adding, setAdding] = useState<{ then: () => void } | null>(null);
  return (
    <>
      <RepositoriesScreen
        api={repositoriesApi}
        // The prerequisite prompt (AppShell) offers installs for missing tools on its own.
        onInstallPrereq={(prereq) => toast("info", t("repositories.page.installHint", { name: prereq.name }))}
        onOpenTask={(taskId) => void navigate(`/tasks/${taskId}`)}
        needsAccount={accounts.data !== undefined && !accounts.data.some((a) => a.enabled && a.has_token)}
        addAccount={(then) => (
          <Button variant="primary" onClick={() => setAdding({ then })}>
            {t("githubAccount.connect")}
          </Button>
        )}
        reachable={reachable}
        cloneBase={"C:\\Code"}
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
