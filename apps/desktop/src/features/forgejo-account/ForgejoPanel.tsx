/**
 * Forgejo's page in the Marketplace: connect an account, see what it adds, and what GitHub has
 * that Forgejo does not get yet, each switched off with its reason. Nothing here pretends to work.
 */
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import { Button } from "@/components/ui";
import { gitAccountsKey, githubApi } from "@/lib/api-github-account";
import { useT } from "@/lib/i18n";
import { DetailSection } from "../marketplace/components";
import { ForgejoAccounts } from "./ForgejoAccounts";
import { forgejoAccounts, NOT_FOR_FORGEJO } from "./logic";

export function ForgejoPanel() {
  const t = useT();
  const accounts = useQuery({ queryKey: gitAccountsKey, queryFn: githubApi.accounts });
  const on = forgejoAccounts(accounts.data ?? []).some((a) => a.has_token);
  return (
    <>
      <ForgejoAccounts />
      <DetailSection title={t("forgejoAccount.addsTitle")}>
        <ul className="gh-adds">
          <li>
            <strong>{t("forgejoAccount.reposTitle")}</strong>
            <span className="muted">{t("forgejoAccount.reposBody")}</span>
            {on && <Link to="/repositories">{t("forgejoAccount.reposOpen")}</Link>}
          </li>
          <li>
            <strong>{t("forgejoAccount.prTitle")}</strong>
            <span className="muted">{t("forgejoAccount.prBody")}</span>
          </li>
          <li>
            <strong>{t("forgejoAccount.checksTitle")}</strong>
            <span className="muted">{t("forgejoAccount.checksBody")}</span>
          </li>
          <li>
            <strong>{t("forgejoAccount.fixesTitle")}</strong>
            <span className="muted">{t("forgejoAccount.fixesBody")}</span>
          </li>
          <li>
            <strong>{t("forgejoAccount.commentsTitle")}</strong>
            <span className="muted">{t("forgejoAccount.commentsBody")}</span>
          </li>
        </ul>
      </DetailSection>
      <DetailSection title={t("forgejoAccount.notYetTitle")}>
        <p className="muted">{t("forgejoAccount.notYetBody")}</p>
        <ul className="gh-adds">
          {NOT_FOR_FORGEJO.map((item) => (
            <li key={item}>
              <strong>{t(`forgejoAccount.notYet.${item}`)}</strong>
              <span className="muted">{t(`forgejoAccount.why.${item}`)}</span>
              <span>
                <Button size="sm" why={t(`forgejoAccount.why.${item}`)}>
                  {t("forgejoAccount.setUp")}
                </Button>
              </span>
            </li>
          ))}
        </ul>
      </DetailSection>
    </>
  );
}
