import { useMutation, useQuery } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton, Spinner } from "@/components/ui";
import { issuerHost, mcpSignInApi, type OwnClient, type SignInPlan } from "@/lib/api-mcp-sign-in";
import type { McpServerId } from "@/lib/api-extensions";
import { useT } from "@/lib/i18n";

/** Shows who signs the owner in and what they will be asked for, then waits for the browser. */
export function SignInDialog({ serverId, serverName, onClose, onDone }: { serverId: McpServerId; serverName: string; onClose: () => void; onDone: () => void }) {
  const t = useT();
  const [client, setClient] = useState<OwnClient>({ id: "", secret: null });
  const plan = useQuery({ queryKey: ["mcp-sign-in-plan", serverId], queryFn: () => mcpSignInApi.plan(serverId), retry: false, gcTime: 0, staleTime: Infinity, refetchOnWindowFocus: false });
  const signIn = useMutation({
    mutationFn: (p: SignInPlan) => mcpSignInApi.signIn(serverId, p, p.needs_own_client ? client : null, { title: t("mcpSignIn.pageTitle"), text: t("mcpSignIn.pageText") }),
    onSuccess: onDone,
  });
  const close = () => {
    // Nothing is left waiting; if cancelling fails, the wait ends by itself.
    if (signIn.isPending) void mcpSignInApi.cancel(serverId).catch(() => undefined);
    onClose();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (plan.data && !signIn.isPending) signIn.mutate(plan.data);
  };
  const ready = plan.data && (!plan.data.needs_own_client || client.id.trim() !== "");
  return (
    <Dialog
      open
      onClose={close}
      title={t("mcpSignIn.title", { name: serverName })}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="mcp-sign-in" busy={signIn.isPending} why={!ready && t("whyOff.missing")}>
            {t("mcpSignIn.open")}
          </Button>
        </>
      }
    >
      {plan.isPending && <Skeleton lines={3} />}
      {plan.error && <ErrorState compact error={plan.error} title={t("mcpSignIn.notPossible")} onRetry={() => void plan.refetch()} />}
      {plan.data && (
        <form id="mcp-sign-in" className="form" onSubmit={submit}>
          <PlanFacts plan={plan.data} />
          {plan.data.needs_own_client && <OwnClientFields plan={plan.data} client={client} onChange={setClient} />}
          {signIn.isPending && <Spinner label={t("mcpSignIn.waiting")} />}
          {signIn.error && <ErrorState compact error={signIn.error} title={t("mcpSignIn.failed")} />}
        </form>
      )}
    </Dialog>
  );
}

export function PlanFacts({ plan }: { plan: SignInPlan }) {
  const t = useT();
  const issuer = issuerHost(plan.issuer);
  return (
    <>
      <p>{t("mcpSignIn.where", { host: plan.page_host })}</p>
      {plan.page_host !== issuer && (
        <p className="tone-warn" role="alert">
          {t("mcpSignIn.otherAddress", { issuer, host: plan.page_host })}
        </p>
      )}
      <p className="muted">{t("mcpSignIn.checkAddress")}</p>
      {plan.scopes.length > 0 && (
        <>
          <p>{t("mcpSignIn.asksFor")}</p>
          <ul className="plain-list mono selectable">
            {plan.scopes.map((s) => (
              <li key={s}>{s}</li>
            ))}
          </ul>
        </>
      )}
      <p className="muted">{t("mcpSignIn.stillYours")}</p>
    </>
  );
}

export function OwnClientFields({ plan, client, onChange }: { plan: SignInPlan; client: OwnClient; onChange: (c: OwnClient) => void }) {
  const t = useT();
  return (
    <>
      <p>{t("mcpSignIn.ownApp", { host: issuerHost(plan.issuer) })}</p>
      <p className="mono selectable">{plan.own_client_redirect_uri}</p>
      <Field label={t("mcpSignIn.appId")}>{(p) => <input className="input mono" autoComplete="off" value={client.id} onChange={(e) => onChange({ ...client, id: e.target.value })} {...p} />}</Field>
      <Field label={t("mcpSignIn.appSecret")} optional hint={t("mcpSignIn.appSecretHint")}>
        {(p) => <input className="input mono" type="password" autoComplete="off" value={client.secret ?? ""} onChange={(e) => onChange({ ...client, secret: e.target.value || null })} {...p} />}
      </Field>
    </>
  );
}
