/** Before disconnecting: what stops working and what stays, from what is really connected. */
import { useQuery } from "@tanstack/react-query";
import { ErrorState, Skeleton } from "@/components/ui";
import { githubApi, type GithubUse } from "@/lib/api-github-account";
import { useT } from "@/lib/i18n";

export function DisconnectEffects({ accountId, provider = "github" }: { accountId: string; provider?: "github" | "forgejo" }) {
  const t = useT();
  // Asked each time the question is opened: the answer changes with every repository and automation.
  const use = useQuery({ queryKey: ["git-account-use", accountId], queryFn: () => githubApi.use(accountId), staleTime: 0, gcTime: 0 });
  if (use.data) return <DisconnectEffectsView use={use.data} provider={provider} />;
  return (
    <>
      <p>{t("githubAccount.disconnectBody")}</p>
      {use.error ? <ErrorState compact error={use.error} title={t("githubApp.useFailed")} onRetry={() => void use.refetch()} /> : <Skeleton lines={3} />}
    </>
  );
}

/** Exported for tests. */
export function DisconnectEffectsView({ use, provider = "github" }: { use: GithubUse; provider?: "github" | "forgejo" }) {
  const t = useT();
  const names = (list: readonly string[]) => ({ names: list.join(", ") });
  const stops = [
    use.repositories.length > 0 && t("githubApp.stopsRepos", names(use.repositories.map((r) => r.full_name))),
    use.automations.length > 0 && t("githubApp.stopsAutomations", names(use.automations)),
    use.channels.length > 0 && t("githubApp.stopsChannels", names(use.channels)),
    use.employee_tools && t("githubApp.stopsTools"),
  ].filter((line): line is string => line !== false);
  const folders = use.repositories.flatMap((r) => (r.folder ? [r.folder] : []));
  return (
    <>
      {stops.length > 0 && (
        <section className="gh-effects">
          <h3>{t("githubApp.stopsTitle")}</h3>
          <ul>
            {stops.map((line) => (
              <li key={line}>{line}</li>
            ))}
          </ul>
        </section>
      )}
      <section className="gh-effects">
        <h3>{t("githubApp.staysTitle")}</h3>
        <ul>
          {folders.length > 0 && (
            <li>
              {t("githubApp.staysFolders")}
              {folders.map((f) => (
                <span key={f} className="mono selectable gh-folder">
                  {f}
                </span>
              ))}
            </li>
          )}
          <li>{t(provider === "forgejo" ? "forgejoAccount.staysWork" : "githubApp.staysWork")}</li>
        </ul>
      </section>
    </>
  );
}
