import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, Field } from "@/components/ui";
import { grantsApi } from "@/lib/api-grants";
import { GRANTS_KEY, reasonOk } from "@/lib/grants";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Forbid standing grants in a company (revoking the existing ones), or allow them again. */
export function ForbidStandingDialog({ companyId, forbid, onClose }: { companyId: string; forbid: boolean; onClose: () => void }) {
  const client = useQueryClient();
  const [reason, setReason] = useState("");
  const [touched, setTouched] = useState(false);
  const save = useMutation({
    mutationFn: () => grantsApi.setForbidStanding(companyId, forbid, reason.trim()),
    onSuccess: (revoked) => {
      toast("success", forbid ? t("permissions.standingForbidden") : t("permissions.standingAllowed"), forbid ? plural("permissions.revokedCount", revoked.length) : undefined);
      void client.invalidateQueries({ queryKey: GRANTS_KEY });
      onClose();
    },
  });
  const title = forbid ? t("permissions.forbidStanding") : t("permissions.allowStanding");
  return (
    <Dialog
      open
      onClose={onClose}
      size="sm"
      title={title}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant={forbid ? "danger" : "primary"} type="submit" form="grant-forbid" busy={save.isPending}>
            {title}
          </Button>
        </>
      }
    >
      <form
        id="grant-forbid"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          setTouched(true);
          if (reasonOk(reason)) save.mutate();
        }}
      >
        <p>{forbid ? t("permissions.forbidBody") : t("permissions.allowBody")}</p>
        <Field label={t("permissions.reason")} hint={t("permissions.reasonHint")} error={touched && !reasonOk(reason) ? t("permissions.reasonNeeded") : null}>
          {(p) => <input className="input" value={reason} onChange={(e) => setReason(e.target.value)} {...p} />}
        </Field>
        {save.error && <LoadProblem compact error={save.error} title={t("permissions.saveFailed")} />}
      </form>
    </Dialog>
  );
}
