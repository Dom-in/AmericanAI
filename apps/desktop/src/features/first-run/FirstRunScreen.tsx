/**
 * Mounts the first-run setup with the app's real backend. Shown by App on first
 * launch when there is no company yet; stays until the owner clicks Finish.
 */
import { useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { AccountDialog } from "@/features/accounts/AccountDialog";
import { CreateCompanyDialog } from "@/features/companies/CreateCompanyDialog";
import { FREE_KEY_PROVIDERS } from "@/features/free-key-guide/data";
import { findProvider, newAccountFor } from "@/features/free-key-guide/logic";
import { api } from "@/lib/api";
import { setCurrentCompanyId } from "@/lib/company";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { useCatalog } from "@/lib/queries";
import { FirstRun } from "./FirstRun";
import { extrasBackend } from "./backend";
import { saveExtras } from "./extras";
import { connectionsFrom, markFirstRunDone } from "./gate";
import { appLocaleAdapter } from "./locale";
import type { FirstRunAdapter } from "./types";

type Overlay = "account" | "company" | null;

export function FirstRunScreen({ onFinish }: { onFinish: () => void }) {
  const client = useQueryClient();
  const catalog = useCatalog();
  const [overlay, setOverlay] = useState<Overlay>(null);
  const closed = useRef<(() => void) | null>(null);

  /** Opens a dialog and resolves when it closes. */
  const openOverlay = (which: Exclude<Overlay, null>) =>
    new Promise<void>((resolve) => {
      closed.current = resolve;
      setOverlay(which);
    });
  const closeOverlay = () => {
    setOverlay(null);
    closed.current?.();
    closed.current = null;
    void client.invalidateQueries();
  };

  const adapter: FirstRunAdapter = {
    ...appLocaleAdapter(),
    getConnections: async () => {
      const [accounts, probes] = await Promise.all([api.accountsList(), api.localProbeAll()]);
      return connectionsFrom(accounts, probes);
    },
    addApiKey: () => {
      // The provider list must be loaded to add a key; until then the button reports why.
      if (!catalog.data) throw catalog.error ?? new Error(t("firstRun.catalogLoading"));
      return openOverlay("account");
    },
    saveApiKey: async (kind, key) => {
      const provider = findProvider(FREE_KEY_PROVIDERS, kind);
      if (!provider) throw new Error(kind);
      await api.accountAdd(newAccountFor(provider, key));
    },
    openExternal: (url) => {
      window.open(url, "_blank", "noopener,noreferrer");
    },
    startCompanyWizard: () => openOverlay("company"),
    saveExtras: async (extras) => {
      await saveExtras(extrasBackend, extras);
      void client.invalidateQueries({ queryKey: queryKeys.settings });
    },
    finish: () => {
      // The extras were saved to the backend when the owner left the Extras step.
      markFirstRunDone();
      onFinish();
    },
  };

  return (
    <div className="page-scroll">
      <div className="page">
        <FirstRun adapter={adapter} />
        {overlay === "account" && catalog.data && <AccountDialog catalog={catalog.data} account={null} models={[]} onClose={closeOverlay} onAdded={closeOverlay} />}
        {overlay === "company" && (
          <CreateCompanyDialog
            onClose={closeOverlay}
            onCreated={(c) => {
              setCurrentCompanyId(c.id);
              closeOverlay();
            }}
          />
        )}
      </div>
    </div>
  );
}
