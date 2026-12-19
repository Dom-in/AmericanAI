import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, Field } from "@/components/ui";
import { grantsApi, type Grant } from "@/lib/api-grants";
import { GRANTS_KEY, reasonOk } from "@/lib/grants";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Revoke one grant. The reason is required and kept in the audit trail. */
export function RevokeDialog({ grant, onClose }: { grant: Grant; onClose: () => void }) {
  const client = useQueryClient();
  const [reason, setReason] = useState("");
  const [touched, setTouched] = useState(false);
  const revoke = useMutation({
    mutationFn: () => grantsApi.revoke(grant.id, reason.trim()),
    onSuccess: () => {
      toast("success", t("permissions.revoked"));
      void client.invalidateQueries({ queryKey: GRANTS_KEY });
      onClose();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      size="sm"
      title={t("permissions.revokeTitle")}
      description={grant.summary}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="danger" type="submit" form="grant-revoke" busy={revoke.isPending}>
            {t("permissions.revoke")}
          </Button>
        </>
      }
    >
      <form
        id="grant-revoke"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          setTouched(true);
          if (reasonOk(reason)) revoke.mutate();
        }}
      >
        <p>{t("permissions.revokeBody")}</p>
        <Field label={t("permissions.reason")} hint={t("permissions.reasonHint")} error={touched && !reasonOk(reason) ? t("permissions.reasonNeeded") : null}>
          {(p) => <input className="input" value={reason} onChange={(e) => setReason(e.target.value)} {...p} />}
        </Field>
        {revoke.error && <LoadProblem compact error={revoke.error} title={t("permissions.revokeFailed")} />}
      </form>
    </Dialog>
  );
}
