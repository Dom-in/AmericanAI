import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { appsApi, type AppEntry, type AppScope } from "@/lib/api-apps";
import type { GitAccount } from "@/lib/api-github-account";
import { queryKeys } from "@/lib/events";
import { t, useT } from "@/lib/i18n";
import { useCompanies, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { commandLine } from "./logic";

/** The choice of a key of its own instead of a connected account. */
const OWN_KEY = "own-key";

/**
 * Connect an app: who it is for, and the credentials it needs. What is typed
 * is sent once, straight to the credential store, and cleared here whether
 * the connection works or not. GitHub's tools use a connected account
 * (`gitAccounts`), limited by the app to the company's repositories, or a
 * separate key that the person limits themselves.
 */
export function ConnectDialog({ app, gitAccounts, onClose }: { app: AppEntry | null; gitAccounts?: readonly GitAccount[]; onClose: () => void }) {
  useT();
  const client = useQueryClient();
  const companies = useCompanies();
  const [companyId, setCompanyId] = useState("");
  const [employeeId, setEmployeeId] = useState("");
  const [values, setValues] = useState<Record<string, string>>({});
  const [chosenAccount, setAccount] = useState("");
  const gitAccount = chosenAccount === OWN_KEY ? undefined : chosenAccount || gitAccounts?.[0]?.id;
  const org = useOrgView(companyId || null);
  const close = () => {
    setValues({});
    setAccount("");
    onClose();
  };
  const connect = useMutation({
    mutationFn: (input: Parameters<typeof appsApi.connect>[0]) => appsApi.connect(input),
    onSettled: () => setValues({}),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      toast("success", gitAccounts ? t("githubApp.toolsTitle") : t("marketplaceApps.connectedToast", { name: app?.name ?? "" }), t("marketplaceApps.connectedToastBody"));
      close();
    },
  });
  if (!app) return null;
  const needs = gitAccount ? [] : app.needs.filter((n) => n.kind !== "oauth");
  const ready = companyId !== "" && needs.every((n) => (values[n.id] ?? "").trim() !== "");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const scope: AppScope = employeeId ? { kind: "employee", company_id: companyId, employee_id: employeeId } : { kind: "company", company_id: companyId };
    connect.mutate({ app_id: app.id, scope, values, ...(gitAccount ? { git_account: gitAccount } : {}) });
  };
  const command = commandLine(app);
  return (
    <Dialog
      open
      onClose={close}
      title={gitAccounts ? t("githubApp.toolsGive") : t("marketplaceApps.connectTitle", { name: app.name })}
      description={gitAccounts ? t("githubApp.toolsConnectDesc") : t("marketplaceApps.connectDescription")}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="connect-app" busy={connect.isPending} why={!ready && t("whyOff.missing")}>
            {t("marketplaceApps.connect")}
          </Button>
        </>
      }
    >
      <form id="connect-app" className="form" onSubmit={submit} autoComplete="off">
        <Field label={t("marketplaceApps.forCompany")}>
          {(p) => (
            <select
              className="input"
              value={companyId}
              onChange={(e) => {
                setCompanyId(e.target.value);
                setEmployeeId("");
              }}
              {...p}
            >
              <option value="">{t("marketplaceApps.pickCompany")}</option>
              {companies.data?.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("marketplaceApps.forWhom")} hint={t("marketplaceApps.forWhomHint")}>
          {(p) => (
            <select className="select" value={employeeId} disabled={!companyId} onChange={(e) => setEmployeeId(e.target.value)} {...p}>
              <option value="">{t("marketplaceApps.wholeCompany")}</option>
              {org.data?.employees.map((row) => (
                <option key={row.employee.id} value={row.employee.id}>
                  {row.employee.name}
                </option>
              ))}
            </select>
          )}
        </Field>
        {gitAccounts && (
          <Field label={t("githubApp.toolsKey")}>
            {(p) => (
              <select className="select" value={gitAccount ?? OWN_KEY}
                onChange={(e) => {
                  setAccount(e.target.value);
                  setValues({});
                }} {...p}>
                {gitAccounts.map((a) => (
                  <option key={a.id} value={a.id}>
                    {t("githubApp.toolsAccount")}: {a.display_name}
                  </option>
                ))}
                <option value={OWN_KEY}>{t("githubApp.toolsOwnKey")}</option>
              </select>
            )}
          </Field>
        )}
        {gitAccounts && <p>{t(gitAccount ? "githubApp.toolsReach" : "githubApp.toolsOwnReach")}</p>}
        {needs.map((n) => (
          <Field key={n.id} label={n.label} hint={n.hint ?? undefined}>
            {(p) => (
              <input
                className="input mono"
                type={n.kind === "setting" ? "url" : "password"}
                autoComplete="off"
                spellCheck={false}
                value={values[n.id] ?? ""}
                onChange={(e) => setValues((v) => ({ ...v, [n.id]: e.target.value }))}
                {...p}
              />
            )}
          </Field>
        ))}
        {needs.some((n) => n.kind !== "setting") && <p className="muted">{t("marketplaceApps.secretNote")}</p>}
        {command && (
          <p className="muted">
            {t("marketplaceApps.commandNote")} <code className="selectable">{command}</code>
          </p>
        )}
        <p className="muted">{t("marketplaceApps.noAccessNote")}</p>
        {connect.error && <ErrorState compact error={connect.error} title={t("marketplaceApps.connectFailed")} />}
      </form>
    </Dialog>
  );
}
