/** GitHub used to be connected on the AI accounts page. Who did that finds the way; nobody else is asked about GitHub there. */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { gitAccountsKey, githubApi } from "@/lib/api-github-account";
import { useT } from "@/lib/i18n";

export function GitHubMoved() {
  const t = useT();
  const accounts = useQuery({ queryKey: gitAccountsKey, queryFn: githubApi.accounts });
  if (!accounts.data?.some((a) => a.provider === "github")) return null;
  return (
    <p className="muted">
      {t("githubApp.moved")} <Link to="/marketplace/apps/github">{t("githubApp.movedLink")}</Link>
    </p>
  );
}
