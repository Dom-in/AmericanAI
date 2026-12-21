/**
 * The guided start over the app's real backend. Shown by App on first launch
 * while there is no company, and by `/welcome` for as long as there is none.
 * With `connectFor`, its first step only: connect an AI for an employee the
 * start made without one (`/connect-ai/<employee>`).
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { AccountDialog } from "@/features/accounts/AccountDialog";
import { useChatGptAccounts } from "@/features/chatgpt-sign-in";
import { FreeKeyGuide } from "@/features/free-key-guide/FreeKeyGuide";
import { api } from "@/lib/api";
import { chatgptApi } from "@/lib/api-chatgpt";
import { simpleStartApi } from "@/lib/api-simple-start";
import { vendorSignInApi } from "@/lib/api-vendor-sign-in";
import { setCurrentCompanyId } from "@/lib/company";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { setOnboardingDismissed } from "@/lib/onboarding";
import { useCatalog, useCompanies, useLocalProbes } from "@/lib/queries";
import { runStatusApi } from "@/lib/api-run-status";
import { saveStarter, starterFor } from "@/lib/starter";
import { ErrorState, Skeleton } from "@/components/ui";
import { connectKey, type StartBackend } from "./actions";
import type { AccountSlot } from "./ConnectStep";
import { extrasBackend } from "./backend";
import { presenceOffForNewInstall } from "./extras";
import { FirstRun } from "./FirstRun";
import { EMPTY_PROGRESS, accountOption, hasProgress, loadProgress, planOption, saveProgress, withPlans } from "./flow";
import { markFirstRunDone } from "./gate";
import { appLocaleAdapter } from "./locale";
import { OwnAccount } from "./OwnAccount";
import { OwnChatGpt } from "./OwnChatGpt";

/**
 * The vendor app whose account the owner can use. One belongs here only when an
 * employee on it can answer in the chat (`CHAT_AGENT` in simple_start.rs); a
 * sign-in that leads nowhere is worse than none.
 */
const OWN_ACCOUNT = "claude-code";

const backend: StartBackend = {
  addAccount: api.accountAdd,
  removeAccount: api.accountRemove,
  discover: api.modelsDiscover,
  models: simpleStartApi.models,
  begin: simpleStartApi.begin,
  connect: simpleStartApi.connect,
  allowPlan: (id, allowed) => chatgptApi.setBackgroundUse(id, allowed),
};

/** Work that waited for an AI goes on, when it can. Not being able to is no failure: the chat says why it waits. */
async function keepGoing(employeeId: string): Promise<void> {
  try {
    const line = await runStatusApi.employee(employeeId);
    if (line?.phase === "waiting" && line.keep_going) await runStatusApi.keepGoing(line.run_id);
  } catch (e) {
    console.warn("waiting work did not go on after an AI was connected", e);
  }
}

export function FirstRunScreen({ onFinish, firstLaunch = false, connectFor }: { onFinish: (path: string) => void; firstLaunch?: boolean; connectFor?: { employeeId: string; name: string } }) {
  const client = useQueryClient();
  const catalog = useCatalog();
  const probes = useLocalProbes();
  const models = useQuery({ queryKey: [...queryKeys.models, "simple-start"], queryFn: simpleStartApi.models });
  // The same entry as the sign-in card's, which asks again while a sign-in runs.
  const own = useQuery({ queryKey: [...queryKeys.extAgents, "vendor-sign-in", OWN_ACCOUNT], queryFn: () => vendorSignInApi.get(OWN_ACCOUNT) });
  const account = accountOption(own.data, t("firstRun.hire.yourAccount"));
  const plans = useChatGptAccounts();
  const companies = useCompanies();
  const options = useMemo(() => withPlans(models.data ?? [], plans.data ?? []), [models.data, plans.data]);
  const slots: AccountSlot[] = own.isPending ? [] : [{ id: OWN_ACCOUNT, render: (use) => <OwnAccount agentId={OWN_ACCOUNT} title={own.data && !own.data.installed ? t("vendorSignIn.use", { account: own.data.account_name }) : null} option={account} onUse={use} /> }];
  if (!plans.isPending) slots.push({ id: "chatgpt", render: (use) => <OwnChatGpt option={planOption(options, plans.data ?? [])} onConnected={() => void refresh()} onUse={use} /> });
  const [overlay, setOverlay] = useState<"free-key" | "account" | null>(null);

  const checked = useRef(false);
  useEffect(() => {
    if (!firstLaunch || checked.current || hasProgress()) return;
    checked.current = true;
    presenceOffForNewInstall(extrasBackend).then(
      () => saveProgress(loadProgress() ?? EMPTY_PROGRESS),
      (e: unknown) => console.warn("Discord presence could not be switched off for a new install; trying again next launch", e),
    );
  }, [firstLaunch]);

  const refresh = async () => {
    void probes.refetch();
    void client.invalidateQueries({ queryKey: queryKeys.accounts });
    // Also the chat's own model list, so the employee's AI is there when the chat opens.
    void client.invalidateQueries({ queryKey: queryKeys.models });
    await models.refetch();
  };
  const close = () => {
    setOverlay(null);
    void refresh();
  };
  const leave = (path: string) => {
    if (!connectFor) markFirstRunDone();
    onFinish(path);
  };
  const connectedFor = connectFor && {
    ...connectFor,
    onConnected: (demo: boolean) => {
      const starter = starterFor(connectFor.employeeId);
      if (starter) saveStarter({ ...starter, demo, noAi: false });
      void keepGoing(connectFor.employeeId).finally(() => {
        for (const key of [queryKeys.org, queryKeys.staffing, queryKeys.teamChatList, queryKeys.work, queryKeys.tasks]) void client.invalidateQueries({ queryKey: key });
        onFinish(`/chat/${connectFor.employeeId}`);
      });
    },
  };

  if (models.isPending || catalog.isPending) return <Skeleton lines={6} />;
  const broken = models.error ?? catalog.error;
  if (broken && !(models.data && catalog.data)) {
    return (
      <ErrorState
        error={broken}
        title={t("firstRun.problem.open")}
        onRetry={() => {
          void models.refetch();
          void catalog.refetch();
        }}
      />
    );
  }

  return (
    <div className="page-scroll">
      <FirstRun
        backend={backend}
        locale={appLocaleAdapter()}
        accounts={slots}
        models={account ? [account, ...options] : options}
        probes={probes.data ?? []}
        looking={probes.isFetching || own.isPending || plans.isPending}
        catalog={catalog.data ?? []}
        companies={companies.data}
        onCompanies={companies.error ? () => void companies.refetch() : undefined}
        onRefresh={refresh}
        onFreeKey={() => setOverlay("free-key")}
        onOther={() => setOverlay("account")}
        onStarted={(made, who) => {
          for (const key of [queryKeys.companies, queryKeys.org, queryKeys.staffing, queryKeys.teamChatList]) void client.invalidateQueries({ queryKey: key });
          setCurrentCompanyId(made.company_id);
          // The checklist would ask for the same things again; Settings still has it.
          setOnboardingDismissed(true);
          // The goal is the company's (its mission), not a message: the box stays empty until the owner writes.
          saveStarter({ employeeId: made.employee_id, employee: who.name, title: who.title, goal: who.goal, demo: who.demo, noAi: who.noAi });
          leave(`/chat/${made.employee_id}`);
        }}
        onSkip={() => leave(connectFor ? `/chat/${connectFor.employeeId}` : "/")}
        connectFor={connectedFor}
      />
      {overlay === "free-key" && (
        <Dialog open onClose={close} title={t("firstRun.key.free")}>
          <FreeKeyGuide
            onClose={close}
            adapter={{
              openExternal: (url) => {
                window.open(url, "_blank", "noopener,noreferrer");
              },
              onKeyReady: async (kind, key) => {
                const service = catalog.data?.find((d) => d.kind === kind);
                if (!service) throw new Error(kind);
                const r = await connectKey(backend, service, key);
                if (!r.ok) throw new Error(`${r.problem.title}. ${r.problem.detail}`);
              },
            }}
          />
        </Dialog>
      )}
      {overlay === "account" && catalog.data && (
        <AccountDialog
          catalog={catalog.data}
          account={null}
          models={[]}
          onClose={() => setOverlay(null)}
          onAdded={(a) => {
            setOverlay(null);
            // Without its model list the new account could answer nothing.
            api.modelsDiscover(a.id).then(refresh, refresh);
          }}
        />
      )}
    </div>
  );
}
