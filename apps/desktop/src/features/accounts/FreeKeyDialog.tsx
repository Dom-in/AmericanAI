import { Dialog } from "@/components/Dialog";
import { FreeKeyGuide } from "@/features/free-key-guide/FreeKeyGuide";
import { FREE_KEY_PROVIDERS } from "@/features/free-key-guide/data";
import { findProvider, newAccountFor } from "@/features/free-key-guide/logic";
import { api, type ProviderAccount } from "@/lib/api";
import { t } from "@/lib/i18n";

/** The free-key guide in a dialog. `onAdded` gets the saved account; the guide stays open to say what happens next. */
export function FreeKeyDialog({ onClose, onAdded }: { onClose: () => void; onAdded: (account: ProviderAccount) => void }) {
  return (
    <Dialog open onClose={onClose} title={t("freeKeyGuide.title")}>
      <FreeKeyGuide
        bare
        onClose={onClose}
        adapter={{
          openExternal: (url) => {
            window.open(url, "_blank", "noopener,noreferrer");
          },
          onKeyReady: async (kind, key) => {
            const provider = findProvider(FREE_KEY_PROVIDERS, kind);
            if (!provider) throw new Error(kind);
            onAdded(await api.accountAdd(newAccountFor(provider, key)));
          },
        }}
      />
    </Dialog>
  );
}
