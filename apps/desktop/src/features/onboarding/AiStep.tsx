/** Onboarding step 1: connect an AI account or a local model server. */
import { useQueryClient } from "@tanstack/react-query";
import { Cpu, KeyRound, Radar, Sparkles } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router";
import { MOCK_ACCOUNT_NAME, useAppActions } from "@/app/actions";
import { Button, ErrorState, Status } from "@/components/ui";
import { AccountDialog } from "@/features/accounts/AccountDialog";
import { PAIRED_DEVICE, api, toAppError, type ProviderAccount, type ProviderDescriptor } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { plural, useT } from "@/lib/i18n";
import { type OnboardingProgress } from "@/lib/onboarding";
import { useAccounts, useCatalog, useLocalProbes } from "@/lib/queries";
import { rich } from "@/components/RichText";
import { toast } from "@/lib/toast";

// ---- step 1: an AI account or a local model ----------------------------------------

export function AiStep({ progress: p }: { progress: OnboardingProgress }) {
  const t = useT();
  const client = useQueryClient();
  const actions = useAppActions();
  const catalog = useCatalog();
  const accounts = useAccounts();
  const probes = useLocalProbes();
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);

  const servers = useMemo(() => (catalog.data ?? []).filter((d) => d.local && d.protocol !== "mock" && d.kind !== PAIRED_DEVICE), [catalog.data]);
  const reachable = (probes.data ?? []).filter((probe) => probe.reachable && servers.some((d) => d.kind === probe.provider));
  const hasMock = (accounts.data ?? []).some((a) => a.provider === "mock");

  const discover = async (account: ProviderAccount, name: string) => {
    try {
      const report = await api.modelsDiscover(account.id);
      toast("success", t("onboarding.ai.connected", { name }), plural("onboarding.ai.listed", report.models_found));
    } catch (e) {
      const err = toAppError(e);
      toast("error", t("onboarding.ai.listFailed", { name }), `${failureCopy(err.providerKind).title}: ${err.message}`);
    }
  };

  const connectLocal = async (d: ProviderDescriptor) => {
    setBusy(d.kind);
    try {
      await discover(await api.accountAdd({ provider: d.kind, display_name: d.name }), d.name);
    } catch (e) {
      toast("error", t("onboarding.ai.couldNotAdd", { name: d.name }), toAppError(e).message);
    } finally {
      setBusy(null);
    }
  };

  const addMock = async () => {
    setBusy("mock");
    try {
      await actions.addMockAccount();
    } finally {
      setBusy(null);
    }
  };

  return (
    <div className="stack">
      {p.ai.done && (
        <p className={p.ai.mockOnly ? "onboard-note tone-warn" : "onboard-note"}>
          {p.ai.mockOnly
            ? t("onboarding.ai.mockOnly", { name: MOCK_ACCOUNT_NAME })
            : p.ai.apps.length > 0
              ? t("onboarding.ai.signedInApp", { apps: p.ai.apps.join(", ") })
            : t("onboarding.ai.ready", {
                models: plural("onboarding.nModels", p.ai.usableModels),
                kinds: [p.ai.localModels > 0 && plural("onboarding.ai.nLocal", p.ai.localModels), p.ai.cloudModels > 0 && plural("onboarding.ai.nCloud", p.ai.cloudModels)].filter(Boolean).join(", "),
              })}
        </p>
      )}
      {p.ai.accountsWithoutModels && (
        <p className="onboard-note tone-warn">
          {rich(t("onboarding.ai.noModels"), { accounts: <Link to="/accounts">{t("onboarding.ai.accountsLink")}</Link> })}
        </p>
      )}

      <section className="onboard-option" aria-labelledby="onboard-local">
        <header>
          <Cpu size={16} aria-hidden />
          <h3 id="onboard-local">{t("onboarding.local.title")}</h3>
          <span className="faint">{t("onboarding.local.sub")}</span>
        </header>
        {probes.isFetching ? (
          <p className="muted">{t("onboarding.local.looking")}</p>
        ) : probes.error ? (
          <ErrorState compact error={probes.error} title={t("onboarding.local.detectFailed")} />
        ) : reachable.length === 0 ? (
          <p className="muted">{t("onboarding.local.none", { servers: servers.map((d) => d.name).join(", ") || t("onboarding.local.aServer") })}</p>
        ) : (
          <ul className="onboard-list">
            {reachable.map((probe) => {
              const d = servers.find((s) => s.kind === probe.provider);
              if (!d) return null;
              const connected = probe.existing_account_ids.length > 0;
              return (
                <li key={probe.provider}>
                  <div className="cell-stack">
                    <span>{probe.provider_name}</span>
                    <small className="truncate" title={probe.models.join(", ")}>
                      {rich(t("onboarding.local.answering", { models: plural("onboarding.nModels", probe.models.length) }), { url: <span className="mono">{probe.base_url}</span> })}
                    </small>
                  </div>
                  {connected ? (
                    <Status tone="ok">{t("onboarding.local.connected")}</Status>
                  ) : (
                    <Button size="sm" variant="primary" onClick={() => void connectLocal(d)} busy={busy === d.kind}>
                      {t("onboarding.local.connect")}
                    </Button>
                  )}
                </li>
              );
            })}
          </ul>
        )}
        <div className="onboard-actions">
          <Button size="sm" icon={Radar} onClick={() => void client.invalidateQueries({ queryKey: queryKeys.localProbes })} busy={probes.isFetching}>
            {t("onboarding.local.detectAgain")}
          </Button>
          <Link to="/local" className="link-btn">
            {t("onboarding.local.settings")}
          </Link>
        </div>
      </section>

      <section className="onboard-option" aria-labelledby="onboard-cloud">
        <header>
          <KeyRound size={16} aria-hidden />
          <h3 id="onboard-cloud">{t("onboarding.cloud.title")}</h3>
          <span className="faint">{t("onboarding.cloud.sub")}</span>
        </header>
        <p className="muted">{t("onboarding.cloud.text")}</p>
        <div className="onboard-actions">
          <Button size="sm" variant={reachable.length === 0 ? "primary" : "secondary"} icon={KeyRound} onClick={() => setAdding(true)} disabled={!catalog.data}>
            {t("onboarding.cloud.add")}
          </Button>
        </div>
      </section>

      {!hasMock && (
        <section className="onboard-option" aria-labelledby="onboard-mock">
          <header>
            <Sparkles size={16} aria-hidden />
            <h3 id="onboard-mock">{t("onboarding.mock.title")}</h3>
            <span className="faint">{t("onboarding.mock.sub")}</span>
          </header>
          <p className="muted">{t("onboarding.mock.text")}</p>
          <div className="onboard-actions">
            <Button size="sm" onClick={() => void addMock()} busy={busy === "mock"}>
              {t("onboarding.mock.use")}
            </Button>
          </div>
        </section>
      )}

      {adding && catalog.data && <AccountDialog catalog={catalog.data} account={null} models={[]} onClose={() => setAdding(false)} onAdded={(account) => void discover(account, account.display_name)} />}
    </div>
  );
}
