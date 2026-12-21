/**
 * GitHub's page in the Marketplace: the one place to connect it, see what it adds, choose who may
 * use it and disconnect. It puts what exists together: the account (features/github-account), the
 * Repositories page, automations, and the app's tools for employees (ConnectionPanel).
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { Button, ErrorState } from "@/components/ui";
import { GitHubAccounts } from "@/features/github-account/GitHubAccounts";
import { refreshGithub } from "@/features/github-account/refresh";
import { GuideLink } from "@/features/pull-request-guide/GuideLink";
import type { AppCard } from "@/lib/api-apps";
import { gitAccountsKey, githubApi } from "@/lib/api-github-account";
import { repositoriesApi } from "@/lib/api-repositories";
import { queryKeys } from "@/lib/events";
import { plural, t, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { UPDATES_APP_ID } from "../../update-posts/model";
import { DetailSection } from "../components";
import { marketplacePath } from "../registry";
import { ConnectDialog } from "./ConnectDialog";
import { ConnectionPanel } from "./ConnectionPanel";

export const GITHUB_APP = "github";

export function GitHubPanel({ card }: { card: AppCard }) {
  useT();
  const accounts = useQuery({ queryKey: gitAccountsKey, queryFn: githubApi.accounts });
  const connected = (accounts.data ?? []).filter((a) => a.provider === "github" && a.has_token);
  const repositories = useQuery({ queryKey: [...queryKeys.repositories, "github-app"], queryFn: repositoriesApi.listRepositories, enabled: connected.length > 0 });
  const count = repositories.data?.length ?? 0;
  const on = connected.length > 0;
  return (
    <>
      <GitHubAccounts />
      <GuideLink intro={t("prGuide.offer")} />
      <DetailSection title={t("githubApp.addsTitle")}>
        <ul className="gh-adds">
          <Added title={t("githubApp.reposTitle")} to={on ? "/repositories" : null} link={t("githubApp.reposOpen")}>
            {count > 0 ? plural("githubApp.reposSome", count) : t("githubApp.reposNone")}
          </Added>
          <Added title={t("githubApp.prTitle")}>{t("githubApp.prBody")}</Added>
          <Added title={t("githubApp.eventsTitle")} to={on ? "/workflows" : null} link={t("githubApp.eventsOpen")}>
            {t("githubApp.eventsBody")}
          </Added>
          <Added title={t("githubApp.postsTitle")} to={on ? marketplacePath("apps", UPDATES_APP_ID) : null} link={t("githubApp.postsOpen")}>
            {t("githubApp.postsBody")}
          </Added>
        </ul>
      </DetailSection>
      <DetailSection title={t("githubApp.whoTitle")}>
        <p>{t("githubApp.whoCode")}</p>
      </DetailSection>
      <EmployeeTools card={card} accounts={connected} />
    </>
  );
}

/** One thing GitHub adds. The link appears once there is something to do there. */
function Added({ title, children, to, link }: { title: string; children: string; to?: string | null; link?: string }) {
  return (
    <li>
      <strong>{title}</strong>
      <span className="muted">{children}</span>
      {to && <Link to={to}>{link}</Link>}
    </li>
  );
}

/** GitHub's own tools for employees. Connecting them gives nobody access: see ConnectionPanel. */
function EmployeeTools({ card, accounts }: { card: AppCard; accounts: Awaited<ReturnType<typeof githubApi.accounts>> }) {
  const client = useQueryClient();
  const [giving, setGiving] = useState(false);
  const { app, connection } = card;
  const first = accounts[0];
  const join = useMutation({
    mutationFn: (id: string) => githubApi.joinTools(id),
    onSuccess: () => {
      refreshGithub(client);
      toast("success", t("githubApp.toolsJoined"), t("githubApp.toolsJoinedBody"));
    },
  });
  if (connection) {
    const words = { title: t("githubApp.toolsTitle"), disconnect: t("githubApp.toolsOff"), confirm: t("githubApp.toolsOffConfirm"), gone: t("githubApp.toolsOffToast"), goneBody: t(first ? "githubApp.toolsOffBody" : "marketplaceApps.disconnectedToastBody") };
    return (
      <>
        <ConnectionPanel app={app} connection={connection} words={words} />
        {connection.git_account ? (
          <p className="muted">{t("githubApp.toolsReach")}</p>
        ) : (
          <div className="stack">
            <p className="muted">
              {t("githubApp.toolsOwn")} {t("githubApp.toolsOwnReach")}
            </p>
            {first && <p className="muted">{t("githubApp.toolsReach")}</p>}
            {first && (
              <div>
                <Button busy={join.isPending} onClick={() => join.mutate(first.id)}>
                  {t("githubApp.toolsJoin")}
                </Button>
              </div>
            )}
            {join.error && <ErrorState compact error={join.error} title={t("marketplaceApps.actionFailed")} />}
          </div>
        )}
      </>
    );
  }
  return (
    <DetailSection title={t("githubApp.toolsTitle")}>
      <p>{t("githubApp.toolsBody")}</p>
      {first ? <Button onClick={() => setGiving(true)}>{t("githubApp.toolsGive")}</Button> : <p className="muted">{t("githubApp.toolsNeedAccount")}</p>}
      <ConnectDialog app={giving ? app : null} gitAccounts={accounts} onClose={() => setGiving(false)} />
    </DetailSection>
  );
}
