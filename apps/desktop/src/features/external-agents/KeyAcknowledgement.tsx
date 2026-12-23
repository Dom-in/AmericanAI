/**
 * Before an app is added in API-key mode: what the key exposes to it, and that its use is paid per
 * use. Add is switched off until the owner ticks that they understood; only then is the
 * acknowledgement sent. The backend still refuses API-key mode without it, and from anyone but
 * the owner (crates/aai-extagent/src/spec.rs, crates/aai-app/src/ext_agents.rs).
 */
import { useState } from "react";
import { Button } from "@/components/ui";
import { Dialog } from "@/components/Dialog";
import { t } from "@/lib/i18n";

export function KeyAcknowledgement({ name, busy, onClose, onAdd }: { name: string; busy: boolean; onClose: () => void; onAdd: () => void }) {
  const [understood, setUnderstood] = useState(false);
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("externalAgents.keyAckTitle", { name })}
      size="sm"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" onClick={onAdd} busy={busy} disabled={!understood}>
            {t("externalAgents.keyAckConfirm")}
          </Button>
        </>
      }
    >
      <p>{t("externalAgents.keyAckExposed", { name })}</p>
      <p>{t("externalAgents.keyAckPaid")}</p>
      <p className="muted">{t("externalAgents.keyAckAdvice")}</p>
      <label className="check-row">
        <input type="checkbox" checked={understood} disabled={busy} onChange={(e) => setUnderstood(e.target.checked)} />
        <span>{t("externalAgents.keyAckCheck", { name })}</span>
      </label>
    </Dialog>
  );
}
