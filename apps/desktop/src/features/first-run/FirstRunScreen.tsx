/**
 * The guided start over the app's real backend. Shown by App on first launch
 * while there is no company, and by `/welcome` for as long as there is none.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { AccountDialog } from "@/features/accounts/AccountDialog";
import { FreeKeyGuide } from "@/features/free-key-guide/FreeKeyGuide";
import { api } from "@/lib/api";
import { simpleStartApi } from "@/lib/api-simple-start";
import { setCurrentCompanyId } from "@/lib/company";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { setOnboardingDismissed } from "@/lib/onboarding";
import { useCatalog, useLocalProbes } from "@/lib/queries";
import { saveStarter } from "@/lib/starter";
import { ErrorState, Skeleton } from "@/components/ui";
import { connectKey, type StartBackend } from "./actions";
import type { AccountSlot } from "./ConnectStep";
import { extrasBackend } from "./backend";
import { presenceOffForNewInstall } from "./extras";
import { FirstRun } from "./FirstRun";
import { EMPTY_PROGRESS, hasProgress, loadProgress, saveProgress } from "./flow";
import { markFirstRunDone } from "./gate";
import { appLocaleAdapter } from "./locale";

/**
 * Where the sign-in cards for the owner's own accounts go (Claude, ChatGPT).
 * A card belongs here only when an employee on that account can answer in the
 * chat; a sign-in that leads nowhere is worse than none.
 */
const ACCOUNT_SLOTS: readonly AccountSlot[] = [];

const backend: StartBackend = {
  addAccount: api.accountAdd,
  removeAccount: api.accountRemove,
  discover: api.modelsDiscover,
  models: simpleStartApi.models,
  begin: simpleStartApi.begin,
};

export function FirstRunScreen({ onFinish, firstLaunch = false }: { onFinish: (path: string) => void; firstLaunch?: boolean }) {
  const client = useQueryClient();
  const catalog = useCatalog();
  const probes = useLocalProbes();
  const models = useQuery({ queryKey: [...queryKeys.models, "simple-start"], queryFn: simpleStartApi.models });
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
    markFirstRunDone();
    onFinish(path);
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
        accounts={ACCOUNT_SLOTS}
        models={models.data ?? []}
        probes={probes.data ?? []}
        looking={probes.isFetching}
        catalog={catalog.data ?? []}
        onRefresh={refresh}
        onFreeKey={() => setOverlay("free-key")}
        onOther={() => setOverlay("account")}
        onStarted={(made, who) => {
          for (const key of [queryKeys.companies, queryKeys.org, queryKeys.staffing, queryKeys.conversationList]) void client.invalidateQueries({ queryKey: key });
          setCurrentCompanyId(made.company_id);
          // The checklist would ask for the same things again; Settings still has it.
          setOnboardingDismissed(true);
          saveStarter({ conversationId: made.conversation_id, employee: who.name, title: who.title, goal: who.goal });
          leave(`/workspace/${made.conversation_id}`);
        }}
        onSkip={() => leave("/")}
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
