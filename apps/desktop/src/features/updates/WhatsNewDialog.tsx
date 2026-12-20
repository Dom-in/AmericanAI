import { Download } from "lucide-react";
import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import { t } from "@/lib/i18n";
import type { UpdateInfo } from "./api";
import { releaseDate } from "./updates";

/** The release notes from latest.json, as written there (plain text or Markdown shown as text). */
export function WhatsNewDialog({ open, update, onClose, onUpdate }: { open: boolean; update: UpdateInfo | null; onClose: () => void; onUpdate: (() => void) | null }) {
  if (!update) return null;
  const date = releaseDate(update.date);
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={t("updateBar.whatsNewTitle", { version: update.version })}
      description={date ? t("updates.released", { date }) : undefined}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} data-autofocus>
            {t("common.close")}
          </Button>
          {onUpdate && (
            <Button variant="primary" icon={Download} onClick={onUpdate}>
              {t("updateBar.updateNow")}
            </Button>
          )}
        </>
      }
    >
      {update.notes ? <div className="update-notes selectable">{update.notes}</div> : <p className="muted">{t("updates.noNotes")}</p>}
    </Dialog>
  );
}
